//! Agentless Linux metrics, sampled over one SSH connection per host.
use std::time::{Duration, Instant};

use tokio::{
    sync::{mpsc, watch},
    task::AbortHandle,
    time::{sleep, timeout},
};

use crate::{
    host_trust::TrustStore,
    ssh::{self, Connection, Event, Failure, PROBE_LIMIT, Target},
    system,
};

pub(crate) const INTERVAL: Duration = Duration::from_secs(10);
/// CPU and network rates need two readings, so the second one comes early.
const FIRST_INTERVAL: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(30);
const OUTPUT_LIMIT: usize = 256 * 1024;
/// Read-only and POSIX. `df -l` skips network mounts, which can hang; BusyBox lacks it.
const COMMAND: &str = "echo @stat; grep '^cpu' /proc/stat; echo @mem; cat /proc/meminfo; \
    echo @load; cat /proc/loadavg; echo @up; cat /proc/uptime; echo @net; cat /proc/net/dev; \
    echo @df; df -P -k -l 2>/dev/null || df -P -k";

/// Sizes are in KiB.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Usage {
    pub(crate) used: u64,
    pub(crate) total: u64,
}

impl Usage {
    pub(crate) fn fraction(self) -> f32 {
        if self.total == 0 {
            0.
        } else {
            (self.used as f64 / self.total as f64) as f32
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Disk {
    device: String,
    pub(crate) mount: String,
    pub(crate) used: u64,
    pub(crate) total: u64,
    available: u64,
}

impl Disk {
    /// Matches `df`: reserved blocks do not count as free space.
    pub(crate) fn fraction(&self) -> f32 {
        Usage {
            used: self.used,
            total: self.used + self.available,
        }
        .fraction()
    }
}

#[derive(Debug)]
pub(crate) struct Metrics {
    /// Share of all cores busy since the previous reading.
    pub(crate) cpu: Option<f32>,
    pub(crate) cores: u32,
    pub(crate) memory: Usage,
    pub(crate) swap: Usage,
    pub(crate) load: [f32; 3],
    /// Seconds since boot.
    pub(crate) uptime: u64,
    /// Received and sent bytes per second since the previous reading.
    pub(crate) network: Option<(f64, f64)>,
    pub(crate) disks: Vec<Disk>,
}

#[derive(Default)]
struct Sample {
    cpu_total: u64,
    cpu_idle: u64,
    cores: u32,
    memory: Usage,
    swap: Usage,
    load: [f32; 3],
    uptime: f64,
    received: u64,
    sent: u64,
    disks: Vec<Disk>,
}

impl Sample {
    fn parse(output: &str) -> Option<Self> {
        let mut sample = Self::default();
        let mut section = "";
        let (mut free, mut available, mut buffers, mut cached, mut swap_free) = (0, None, 0, 0, 0);
        for line in output.lines() {
            if let Some(name) = line.strip_prefix('@') {
                section = name.trim();
                continue;
            }
            let fields: Vec<_> = line.split_whitespace().collect();
            let number = |index: usize| fields.get(index).and_then(|f| f.parse::<u64>().ok());
            match section {
                "stat" => match fields.first() {
                    Some(&"cpu") => {
                        // Guest time is already part of user time.
                        let ticks: Vec<_> = (1..9).filter_map(number).collect();
                        sample.cpu_total = ticks.iter().sum();
                        sample.cpu_idle = ticks.iter().skip(3).take(2).sum();
                    }
                    Some(label) if label.starts_with("cpu") => sample.cores += 1,
                    _ => {}
                },
                "mem" => {
                    let value = number(1).unwrap_or_default();
                    match fields.first().copied() {
                        Some("MemTotal:") => sample.memory.total = value,
                        Some("MemFree:") => free = value,
                        Some("MemAvailable:") => available = Some(value),
                        Some("Buffers:") => buffers = value,
                        Some("Cached:") => cached = value,
                        Some("SwapTotal:") => sample.swap.total = value,
                        Some("SwapFree:") => swap_free = value,
                        _ => {}
                    }
                }
                "load" => {
                    for (load, field) in sample.load.iter_mut().zip(&fields) {
                        *load = field.parse().ok()?;
                    }
                }
                "up" => {
                    if let Some(field) = fields.first() {
                        sample.uptime = field.parse().ok()?;
                    }
                }
                "net" => {
                    let Some((name, counters)) = line.split_once(':') else {
                        continue;
                    };
                    // Virtual interfaces would count the same traffic twice.
                    if ["lo", "veth", "docker", "br-", "virbr"]
                        .iter()
                        .any(|prefix| name.trim().starts_with(prefix))
                    {
                        continue;
                    }
                    let counters: Vec<_> = counters.split_whitespace().collect();
                    let counter = |index: usize| {
                        counters
                            .get(index)
                            .and_then(|c| c.parse::<u64>().ok())
                            .unwrap_or_default()
                    };
                    sample.received += counter(0);
                    sample.sent += counter(8);
                }
                "df" => {
                    let (Some(total), Some(used), Some(free)) = (number(1), number(2), number(3))
                    else {
                        continue;
                    };
                    if fields.len() < 6 {
                        continue;
                    }
                    let device = fields[0];
                    let mount = fields[5..].join(" ");
                    let physical = device.starts_with("/dev/") && !device.starts_with("/dev/loop");
                    if (mount != "/" && !physical)
                        || sample
                            .disks
                            .iter()
                            .any(|disk| disk.mount == mount || (physical && disk.device == device))
                    {
                        continue;
                    }
                    sample.disks.push(Disk {
                        device: device.to_owned(),
                        mount,
                        used,
                        total,
                        available: free,
                    });
                }
                _ => {}
            }
        }
        // Kernels older than 3.14 do not report MemAvailable.
        let available = available.unwrap_or(free + buffers + cached);
        sample.memory.used = sample.memory.total.saturating_sub(available);
        sample.swap.used = sample.swap.total.saturating_sub(swap_free);
        sample
            .disks
            .sort_by_key(|disk| (disk.mount != "/", disk.mount.clone()));
        (sample.cpu_total > 0 && sample.memory.total > 0 && sample.uptime > 0.).then_some(sample)
    }

    fn metrics(&self, previous: Option<&Self>) -> Metrics {
        let cpu = previous.and_then(|previous| {
            let total = self.cpu_total.checked_sub(previous.cpu_total)?;
            let idle = self.cpu_idle.saturating_sub(previous.cpu_idle);
            (total > 0).then(|| total.saturating_sub(idle) as f32 / total as f32)
        });
        // The server's own clock keeps rates independent of network latency.
        let network = previous.and_then(|previous| {
            let seconds = self.uptime - previous.uptime;
            let received = self.received.checked_sub(previous.received)?;
            let sent = self.sent.checked_sub(previous.sent)?;
            (seconds > 0.).then(|| (received as f64 / seconds, sent as f64 / seconds))
        });
        Metrics {
            cpu,
            cores: self.cores,
            memory: self.memory,
            swap: self.swap,
            load: self.load,
            uptime: self.uptime as u64,
            network,
            disks: self.disks.clone(),
        }
    }
}

pub(crate) enum Update {
    /// A new attempt after a failure.
    Connecting,
    System(&'static str),
    Metrics(Box<Metrics>),
    /// Without `retry` the monitor has stopped and waits for the user.
    Failed {
        message: String,
        retry: bool,
    },
}

pub(crate) const UNVERIFIED: &str = "Falta verificar su huella: conéctate una vez a este host.";
pub(crate) const NEEDS_PASSPHRASE: &str =
    "Su clave pide frase de paso y el monitor no puede usarla.";

/// Polling stops when this is dropped.
pub(crate) struct Watch(AbortHandle);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) fn start(
    target: Target,
    trust: TrustStore,
) -> Result<(Watch, mpsc::Receiver<Update>), String> {
    let (updates, receiver) = mpsc::channel(8);
    let task = ssh::runtime()?.spawn(async move {
        let mut target = target;
        loop {
            let failure = session(&mut target, trust.clone(), &updates).await;
            let retry = failure.retry;
            let failed = Update::Failed {
                message: failure.message,
                retry,
            };
            if updates.send(failed).await.is_err() || !retry {
                return;
            }
            sleep(RETRY).await;
            if updates.send(Update::Connecting).await.is_err() {
                return;
            }
        }
    });
    Ok((Watch(task.abort_handle()), receiver))
}

/// Samples until the connection fails.
async fn session(
    target: &mut Target,
    trust: TrustStore,
    updates: &mpsc::Sender<Update>,
) -> Failure {
    let stop = |message: &str| Failure::from(message);
    let (events, mut challenges) = mpsc::channel(4);
    let connecting = ssh::connect(target.clone(), trust, &events);
    tokio::pin!(connecting);
    let mut unattended = None;
    let connection = loop {
        tokio::select! {
            result = &mut connecting => break result,
            // Nobody is watching to approve a key or type a passphrase.
            Some(challenge) = challenges.recv() => match challenge {
                Event::Verify { reply, .. } => {
                    unattended = Some(UNVERIFIED);
                    let _ = reply.send(false);
                }
                Event::Passphrase(reply) => {
                    unattended = Some(NEEDS_PASSPHRASE);
                    let _ = reply.send(None);
                }
                _ => {}
            },
        }
    };
    let connection = match connection {
        Ok(connection) => connection,
        Err(failure) => return unattended.map_or(failure, stop),
    };
    if target.detect_system
        && let Ok(output) = connection.exec(system::PROBE, PROBE_LIMIT).await
        && let Some(system) = system::identify(&output)
    {
        target.detect_system = false;
        if updates.send(Update::System(system)).await.is_err() {
            return stop("Monitor detenido.");
        }
    }
    let mut sampler = Sampler::default();
    loop {
        let metrics = match sampler.next(&connection).await {
            Ok(metrics) => metrics,
            Err(failure) => return failure,
        };
        let delivery = timeout(INTERVAL, updates.send(Update::Metrics(metrics))).await;
        if !matches!(delivery, Ok(Ok(()))) {
            return stop("Monitor detenido.");
        }
    }
}

/// Reads one server again and again, comparing each reading with the last.
#[derive(Default)]
struct Sampler {
    previous: Option<Sample>,
    due: Option<Instant>,
}

impl Sampler {
    /// Waits until the next reading is due and takes it.
    async fn next(&mut self, connection: &Connection) -> Result<Box<Metrics>, Failure> {
        if let Some(due) = self.due {
            sleep(due.saturating_duration_since(Instant::now())).await;
        }
        let started = Instant::now();
        let output = connection
            .exec(COMMAND, OUTPUT_LIMIT)
            .await
            .map_err(|message| Failure {
                message,
                retry: true,
                reason: ssh::Reason::Network,
            })?;
        let sample = Sample::parse(&output).ok_or_else(|| {
            Failure::from("Las métricas solo están disponibles en servidores Linux.")
        })?;
        let metrics = Box::new(sample.metrics(self.previous.as_ref()));
        let interval = if self.previous.is_none() {
            FIRST_INTERVAL
        } else {
            INTERVAL
        };
        self.previous = Some(sample);
        self.due = Some(started + interval);
        Ok(metrics)
    }
}

/// Reports on the server of an open session, over its own connection, while
/// `wanted`. It never finishes: the session drops it when it ends.
pub(crate) async fn follow(
    connection: &Connection,
    mut wanted: watch::Receiver<bool>,
    events: mpsc::Sender<Event>,
) {
    let mut sampler = Sampler::default();
    loop {
        if !*wanted.borrow() {
            sampler = Sampler::default();
            if wanted.wait_for(|&wanted| wanted).await.is_err() {
                break;
            }
        }
        let reading = sampler.next(connection).await;
        let retry = reading.as_ref().err().map(|failure| failure.retry);
        let reading = reading.map_err(|failure| failure.message);
        if events.send(Event::Metrics(reading)).await.is_err() || retry == Some(false) {
            break;
        }
        if retry.is_some() {
            sleep(RETRY).await;
        }
    }
    std::future::pending().await
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = include_str!("../tests/fixtures/linux-metrics.txt");

    #[test]
    fn reads_memory_load_uptime_and_real_disks() {
        let metrics = Sample::parse(OUTPUT).unwrap().metrics(None);
        assert_eq!(metrics.cores, 2);
        assert_eq!(metrics.cpu, None);
        assert_eq!(metrics.network, None);
        assert_eq!(
            metrics.memory,
            Usage {
                used: 2_000_000,
                total: 8_000_000
            }
        );
        assert_eq!(metrics.swap.used, 500_000);
        assert_eq!(metrics.load, [0.5, 0.4, 0.3]);
        assert_eq!(metrics.uptime, 90_061);
        let mounts: Vec<_> = metrics.disks.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/boot/efi", "/srv/mis datos"]);
        assert!((metrics.disks[0].fraction() - 20. / 76.).abs() < 0.001);
    }

    #[test]
    fn derives_cpu_and_network_rates_from_two_readings() {
        let first = Sample::parse(OUTPUT).unwrap();
        let later = OUTPUT
            .replace("cpu  100 0 50 800 50", "cpu  160 0 70 880 90")
            .replace("90061.25", "90071.25")
            .replace(
                "eth0: 1000000 10 0 0 0 0 0 0 500000",
                "eth0: 1020000 10 0 0 0 0 0 0 505000",
            );
        let metrics = Sample::parse(&later).unwrap().metrics(Some(&first));
        assert!((metrics.cpu.unwrap() - 0.4).abs() < 0.001);
        assert_eq!(metrics.network, Some((2000., 500.)));

        // A reboot resets the counters; that reading has no rates.
        let metrics = first.metrics(Some(&Sample::parse(&later).unwrap()));
        assert_eq!((metrics.cpu, metrics.network), (None, None));
    }

    #[test]
    fn rejects_output_from_systems_without_proc() {
        assert!(Sample::parse("").is_none());
        assert!(Sample::parse("@stat\n@mem\n@df\nFilesystem 1024-blocks\n").is_none());
    }
}
