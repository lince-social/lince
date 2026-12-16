use super::*;

pub(super) fn ns(start:Instant)->u64 {
    u64::try_from(start.elapsed().as_nanos()).unwrap()
}

#[derive(Default)]
pub(super) struct Series {
    total: Vec<u64>,
    queue: Vec<u64>,
    conversion: Vec<u64>,
    node: Vec<u64>,
    bytes: u64,
    misses: usize,
    over_one_ms: usize,
    max_late_ns: u64,
}

#[derive(Default)]
pub(super) struct Call {
    pub total:u64,
    pub conversion:u64,
    pub node:Option<u64>,
    pub bytes:u64,
}

fn distribution(mut rows:Vec<u64>) -> Value {
    if rows.is_empty() { return Value::Null; }
    rows.sort_unstable();
    let at=|percent:usize|rows[(percent*rows.len()).div_ceil(100)-1];
    json!({"p50":at(50),"p95":at(95),"p99":at(99),"max":rows.last().unwrap(),
        "total":rows.iter().sum::<u64>()})
}

impl Series {
    pub fn with_capacity(calls:u64)->Self {
        let count=calls as usize;
        Self { total:Vec::with_capacity(count),queue:Vec::with_capacity(count),
            conversion:Vec::with_capacity(count),node:Vec::with_capacity(count),..Self::default() }
    }
    pub fn push(&mut self,row:Call,queue_ns:u64) {
        if let Some(n)=row.node { self.node.push(n); }
        self.conversion.push(row.conversion);
        self.queue.push(queue_ns);
        self.total.push(row.total);
        self.bytes+=row.bytes;
        self.over_one_ms+=usize::from(row.total>1_000_000);
        let elapsed=queue_ns+row.total;
        self.misses+=usize::from(elapsed>PERIOD);
        self.max_late_ns=self.max_late_ns.max(elapsed.saturating_sub(PERIOD));
    }

    pub fn into_json(self) -> Value {
        let n=self.total.len();
        let elapsed=distribution(self.total);
        json!({"calls":n,"end_to_end_ns":elapsed,
            "meets_1ms_p99":elapsed["p99"].as_u64().unwrap()<=1_000_000,
            "calls_over_1ms":self.over_one_ms,
            "wake_and_backlog_ns":distribution(self.queue),
            "input_envelope_ns":distribution(self.conversion),
            "cell_processor_ns":distribution(self.node),"graph_payload_bytes":self.bytes,
            "missed_20ms":self.misses,"worst_lateness_ns":self.max_late_ns})
    }
}

#[derive(Clone, Copy)]
pub(super) struct Host {
    cpu:u64, children:u64, rss:u64, peak_rss:u64, writes:u64, write_bytes:u64, fds:usize,
}
impl Host {
    pub fn read(pid:u32)->Self {
        let root=PathBuf::from(format!("/proc/{pid}"));
        let stat=fs::read_to_string(root.join("stat")).unwrap();
        let fields=stat.rsplit_once(") ").unwrap().1.split_whitespace().collect::<Vec<_>>();
        let ticks=|index:usize|fields[index-3].parse::<u64>().unwrap();
        let read=|file:&str,key:&str|fs::read_to_string(root.join(file)).unwrap().lines()
            .find_map(|line|line.strip_prefix(key)).unwrap().split_whitespace().next().unwrap()
            .parse::<u64>().unwrap();
        Self {
            cpu:ticks(14)+ticks(15), children:ticks(16)+ticks(17),
            rss:read("status","VmRSS:")*1024, peak_rss:read("status","VmHWM:")*1024,
            writes:read("io","syscw:"),
            write_bytes:read("io","write_bytes:"),
            fds:fs::read_dir(root.join("fd")).unwrap().count(),
        }
    }

    pub fn since(self,start:Self,ticks:u64)->Value {
        let cpu=|after:u64,before:u64|after.saturating_sub(before)*1_000_000_000/ticks;
        json!({"cpu_ns":cpu(self.cpu,start.cpu),
            "finished_children_cpu_ns":cpu(self.children,start.children),
            "start_rss_bytes":start.rss,"end_rss_bytes":self.rss,
            "process_peak_rss_bytes":self.peak_rss,
            "rise_in_high_water_mark_bytes":self.peak_rss.saturating_sub(start.peak_rss),
            "start_fds":start.fds,"end_fds":self.fds,
            "write_syscalls":self.writes.saturating_sub(start.writes),
            "storage_write_bytes":self.write_bytes.saturating_sub(start.write_bytes)})
    }
}

#[cfg(feature="measure")]
pub(super) use cell::geist::metering::{since,snapshot};
#[cfg(not(feature="measure"))]
pub(super) fn snapshot()->[u64;8] { [0;8] }
#[cfg(not(feature="measure"))]
pub(super) fn since(_: [u64;8])->Value { Value::Null }

pub(super) fn load(path:&Path)->Stats {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
pub(super) type Stats=std::collections::BTreeMap<String,u64>;
pub(super) fn add(total:&mut Stats,stats:Stats) {
    for (key,n) in stats {
        // Sequential one-shot workers never coexist. Summing their peaks
        // would look like growth proportional to the number of invocations.
        let peak = key == "worker_peak_rss_bytes";
        let slot = total.entry(key).or_default();
        if peak { *slot = (*slot).max(n); } else { *slot += n; }
    }
}
pub(super) fn delta(end:Stats,start:Stats)->Stats {
    end.into_iter().map(|(k,v)|{
        let diff=v.checked_sub(start[&k]).expect("A provider counter went backwards");
        (k,diff)
    }).collect()
}
