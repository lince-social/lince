//! Native commands restricted to the private, generated display cases.
use super::*;
use crate::driver::geist::display as timeline;
use crate::geist::media::display as square;
use engine::{Engine, actions::Action};
use lince_wire::{Wake, now_ns};
use nucleus::{DecimalValue, geist::graph::Graph, karma::rule_field::RuleFieldInput};
use serde_json::Value;
use std::sync::{OnceLock, atomic::{AtomicBool, AtomicU64}};

pub(crate) static ENABLED: AtomicBool = AtomicBool::new(false);
pub(crate) static WAKES: OnceLock<(Arc<Wake>, Arc<Wake>)> = OnceLock::new();
pub(crate) static ADOPTION: AtomicU64 = AtomicU64::new(0);
static ROUTE: OnceLock<Route> = OnceLock::new();

struct Route {
    pulses: String,
    hits: String,
    rule: String,
    binding: Value,
}

async fn request(engine: &Engine, json: Value) -> Result<Value, String> {
    let request = serde_json::from_value(json).map_err(|e|e.to_string())?;
    engine.geist(None, request).await.map_err(|e|e.to_string())
}

async fn counter(engine: &Engine, slug: &str) -> Result<String, String> {
    engine.act(Action::CreateRecord {
        slug: Some(slug.into()), kind: nucleus::RecordKind::Plain, head: slug.into(),
        body: String::new(), quantity: 0.,
    }, None).await.map_err(|e|e.to_string())?.created.ok_or("Missing media counter".into())
}

impl Route {
    async fn install(engine: &Engine, subject: String) -> Result<Self, String> {
        let pulses = counter(engine, "pulses").await?;
        let hits = counter(engine, "hits").await?;
        let rule = engine.act(Action::SaveKarmaRule {
            rule: None, identity: None, expected_revision: None,
            fields: ["@pulses", "always", "@hits += 1"].map(|s| RuleFieldInput::Text { source:s.into() }),
            request_id: nucleus::new_uid("request"),
        }, None).await.map_err(|e|e.to_string())?.created.ok_or("Missing pulse Rule")?;
        let mut graph = json!(Graph::direct());
        graph["trigger"] = json!({
            "source":"sound", "event":"pulse", "max_age_ms":10000,
            "fields":{
                "score":{"number":{"min":0,"max":1,"unit":"1"}},
                "index":{"unsigned":{"min":0,"max":599}},
                "sequence":{"text":{"bytes":20}}, "end_ns":{"text":{"bytes":20}}, "final":"boolean"
            }
        });
        let saved = request(engine, json!({
            "do":"install","draft":{
                "name":"Display pulse", "runtime":{"graph":graph}, "budget_ms":10000,
                "reads":{"sound":{
                    "owner":"desktop", "member":"event", "version":1, "subject":subject,
                    "part":["media"], "args":null
                }},
                "actions":[{"call":{
                    "owner":"engine","member":"add-quantity","version":1,
                    "subject":pulses,"args":{"delta":1.0}
                }}]
            }
        })).await?;
        let binding = saved["binding"].clone();
        request(engine, json!({"do":"change","binding":binding,"change":"enable"})).await?;
        Ok(Self { pulses, hits, rule, binding })
    }

    async fn release(&self, engine: &Engine) -> Result<Value, String> {
        request(engine, json!({"do":"change","binding":self.binding,"change":"release"})).await?;
        let mut exact = true;
        for id in [&self.pulses,&self.hits] {
            let n = store::facts::level(&engine.store.pool, id).await.map_err(|e|e.to_string())?;
            exact &= n == DecimalValue::from_integer(5);
        }
        let history = engine.act(Action::InspectKarmaRuleHistory {
            rule:self.rule.clone(), limit:10,
        }, None).await.map_err(|e|e.to_string())?.data.ok_or("Missing Rule history")?;
        let entries = history["applications"].as_array().ok_or("Missing applications")?;
        Ok(json!({"exact":exact,"deliveries":entries.len(),
            "applied":entries.iter().filter(|e|e["status"]=="applied").count()}))
    }
}

fn setup(w: &mut World) -> Option<(tokio::runtime::Handle, Arc<Engine>)> {
    let backend = w.ext::<crate::driver::furnish_room::live::Setup>()?;
    Some((backend.0.runtime()?,backend.0.engine()?))
}

fn short() -> bool { std::env::var_os("GEIST_SHORT").is_some() }

#[allow(unsafe_code, reason = "Linux getrusage returns separate peaks for this process and its reaped children")]
fn peak_kib(who: libc::c_int) -> Option<u64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage initializes the complete structure on success. The
    // pointer is writable and valid for the duration of the call.
    if unsafe { libc::getrusage(who, usage.as_mut_ptr()) } != 0 { return None; }
    // SAFETY: the kernel returned success above.
    u64::try_from(unsafe { usage.assume_init() }.ru_maxrss).ok()
}

pub(crate) fn process_memory() -> Value {
    use lince_stage::gpu::ledger;
    json!({
        "process_peak_kib":peak_kib(libc::RUSAGE_SELF),
        "child_peak_kib":peak_kib(libc::RUSAGE_CHILDREN),
        "pressure":lince_laboratory::geist::worker::admission::pressure(),
        "gpu_active_bytes":ledger::DISPLAY_LIVE.load(Ordering::Relaxed),
        "gpu_peak_active_bytes":ledger::DISPLAY_PEAK.load(Ordering::Relaxed),
    })
}

impl Run<'_> {
    pub(super) fn display(&mut self, command: &str) -> Told {
        if !ENABLED.load(Ordering::Acquire) { return Err("Not an isolated display case".into()); }
        let outcome = match command {
            "display/memory" => {
                let (reply,rx) = std::sync::mpsc::channel();
                self.send(StageCtl::ProbeScale { reply });
                let probe = rx.recv_timeout(Duration::from_secs(5)).map_err(|_|"Missing scale memory")?;
                let sample = crate::memory::brief(self.r.poster.as_ref());
                let views = probe.views.iter().filter(|(_,_,frames,v)| v.size==[720,384] && *frames>0).count();
                let allocations = lince_stage::gpu::ledger::snapshot();
                let committed = lince_stage::gpu::ledger::stage_device_bytes(&allocations);
                json!({"sample":sample, "host":process_memory(),
                    "children_running":children_running(), "views":views,
                    "scale":probe.memory,"gpu_committed_bytes":committed,
                    "fds":std::fs::read_dir("/proc/self/fd").map_err(|e|e.to_string())?.count()})
            }
            "display/start" => {
                let subject = find::ask(self.poster()?, |w|square::subject(w))??;
                let (runtime, engine) = find::ask(self.poster()?, setup)?.ok_or("Cell offline")?;
                let route = runtime.block_on(Route::install(&engine, subject))?;
                ROUTE.set(route).map_err(|_|"Duplicate generated source")?;
                let ci = std::env::var("GEIST_HOST").as_deref() == Ok("software");
                find::ask(self.poster()?, move |w| square::start(w,ci))??
            }
            "display/end" => {
                let mut output = find::ask(self.poster()?, square::finish)??;
                let (runtime, engine) = find::ask(self.poster()?, setup)?.ok_or("Cell offline")?;
                let route = ROUTE.get().ok_or("No generated source")?;
                output["karma"] = runtime.block_on(route.release(&engine))?;
                output
            }
            "display/adoption" => {
                let turn = ADOPTION.swap(0, Ordering::AcqRel);
                if turn == 0 { return Err("Missing new adoption transaction".into()); }
                json!({"turn":turn})
            }
            "display/idle" | "display/control" => {
                let (content,stage) = WAKES.get().ok_or("Wake counters not connected")?;
                let sample = || [content.wakes_sent(),stage.wakes_sent(),self.frames()];
                lince_laboratory::geist::runtime::idle::display_idle(
                    command == "display/control", if short() { 1 } else { 60 }, sample,
                )
            }
            "display/motion" | "display/live" => return self.motion(command=="display/live"),
            "display/workflow" => return self.workflow(),
            "display/proxy" => return self.proxy(),
            "display/scale" => {
                let (item,regions) = find::ask(self.poster()?,timeline::regions)??;
                let mut visible = self.output();
                let mut camera = None;
                for (slot,bounds) in regions {
                    let (placed,hidden) = self.r.adder.locate(0,item,slot,bounds)
                        .ok_or("No Stage placement for the camera")?;
                    if hidden { return Err("Hidden Laboratory".into()); }
                    camera.get_or_insert(placed);
                    visible = meets(visible,placed).ok_or("The camera is outside the visible panel")?;
                }
                let (reply, rx) = std::sync::mpsc::channel();
                self.send(StageCtl::ProbeScale { reply });
                let probe = rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "Missing viewport")?;
                let views = probe.views.iter().map(|(slot,serial,frames,v)| {
                    json!({"slot":slot,"serial":serial,"frames":frames,"size":v.size,
                        "instances":v.instances.len(),
                        "triangles":v.instances.iter().map(|i| i.mesh.indices.len()/3).sum::<usize>()})
                }).collect::<Vec<_>>();
                json!({"views":views,"memory":probe.memory,"camera":camera,"visible":visible})
            }
            _ => return Err("Unknown display case".into()),
        };
        Ok(Some(outcome))
    }

    fn motion(&mut self, controlled:bool) -> Told {
        let target = Target {
            role:Some(Role::Button), name:"Next step".into(), nth:None, within:Some("Laboratory".into()),
        };
        let (found, point) = self.point_at(&target)?;
        if found.found.disabled { return Err("Playback control disabled".into()); }
        let poster = self.poster()?.clone();
        let before = find::ask(&poster, timeline::info)??;
        let samples = before["samples"].as_u64().unwrap_or_default() as usize;
        if samples < 3 {
            return Err("Expected a moving study".into());
        }
        let (warm, frames, stride, offset) = if short() {
            (30usize,120usize,30usize,15usize)
        } else {
            (600,3600,30,15)
        };
        let pending = Arc::new(AtomicBool::new(false));
        let (mut skipped,mut clicks) = (0usize,0usize);
        // Include the final state even for long sequences in the shorter
        // rehearsal. Never leave Next step pressed against the end stop.
        let mut phase = if short() { samples.saturating_sub(warm+8) } else { 0 };
        let mut live = if controlled {
            Some(timeline::Live::prepare(before["main"]=="Before decision",warm,frames)?)
        } else { None };
        let origin = now_ns()+10_000_000;
        if let Some(group) = &live { group.start(origin)?; }
        let scheduled = |n:usize| origin + n as u64 * 1_000_000_000 / 60;
        self.check_duration(Duration::from_secs((warm + frames) as u64 / 60 + 1))?;
        for index in 0..=warm+frames {
            let at = scheduled(index);
            thread::sleep(Duration::from_nanos(at.saturating_sub(now_ns())));
            if index == warm + frames { break; }
            let press = index >= warm && (index - warm) % stride == offset;
            if index+1 >= warm && (index+1-warm)%stride==offset && (index+phase)%samples==samples-1 {
                phase+=1;
            }
            let sample = (index+phase)%samples;
            if press {
                let button = lince_wire::button::LEFT;
                self.pointer(point, PointerCtl::Press {button});
                self.pointer(point, PointerCtl::Release {button});
                clicks += 1;
                if !controlled { continue; }
            }
            if now_ns() >= scheduled(index+1) || pending.swap(true,Ordering::AcqRel) {
                skipped += usize::from(index >= warm);
            } else {
                let ready = pending.clone();
                let picture = live.as_mut().and_then(|group|group.pose(at,index>=warm));
                poster.post(move |w| {
                    timeline::advance(w,sample,picture,press);
                    ready.store(false,Ordering::Release);
                });
            }
        }
        let owner = live.map(timeline::Live::finish).transpose()?;
        let after = find::ask(&poster, timeline::info)??;
        Ok(Some(json!({"before":before,"after":after,"issued":clicks,"skipped":skipped,
            "owner":owner,
            "origin_ns":origin,"start_ns":scheduled(warm),"end_ns":scheduled(warm+frames),
            "expected_frames":frames,"at":point})))
    }

    fn proxy(&mut self) -> Told {
        use lince_journal::model::query::{Bounds, Fields, Grant, Server, Source};
        use lince_laboratory::geist::site::context::{Host,Question};
        let count = match std::env::var("GEIST_POPULATION").as_deref() {
            Ok("10000") => 10_000, Ok("100000") => 100_000, Ok("1000000") => 1_000_000,
            _ => return Err("Missing context population".into()),
        };
        let principal = "display";
        let prepared = now_ns();
        let doc = lince_scene::doc::grid(count, 16);
        let mut server = Server::new(1.);
        server.grant(&doc,principal,Grant::new([Source::Local],Fields::ALL));
        let mut host = Host::new(principal);
        let q = Question { task:[3;32], objectives:"Keep the spring unobstructed", tools:b"Inspect",
            images:&[],cap:32768,token_limit:33024,reply_tokens:256 };
        let bounds = Bounds { min:[0.;3], max:[3.5,0.,3.5] };
        let indexed = now_ns();
        let capture = host.capture(&server,&doc,bounds,1,q,|b| Some(b.len()))?;
        let encoded = now_ns();
        if capture.read.members.len() != 64 || capture.page.encoded.len() > q.cap {
            return Err("Wrong authorized scope".into());
        }
        let mut preview = crate::driver::geist::proxy::Preview::default();
        let mut requests = Vec::new();
        for _ in 0..if short() { 3 } else { 101 } {
            // Restore the real study so identical cached views cannot count as fresh draws.
            let restore = find::ask(self.poster()?, |w|timeline::show(w,None))??;
            thread::sleep(Duration::from_millis(if short() { 250 } else { 65 }));
            let start = now_ns();
            let view = preview.show(&server,principal,q.task,&capture,[0.30;3])?;
            let built = now_ns();
            let turn = find::ask(self.poster()?, move |w|timeline::show(w,Some(view)))??;
            requests.push((restore,start,built,turn));
            thread::sleep(Duration::from_millis(if short() { 400 } else { 135 }));
        }
        Ok(Some(json!({"population":count,"index_ns":indexed-prepared,"encode_ns":encoded-indexed,
            "bytes":capture.page.encoded.len(),"tokens":capture.page.tokens,"hits":preview.hits(),
            "requests":requests})))
    }
}
