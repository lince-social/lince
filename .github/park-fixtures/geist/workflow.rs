// This is part of the private display driver. The indexed scene stays in
// memory for every phase. Only Mixed performs the authorized regional reads.
fn regional_reads(
    ready: std::sync::mpsc::SyncSender<()>,
    start: std::sync::mpsc::Receiver<()>,
) -> Result<Value,String> {
    use lince_journal::model::query::{Bounds, Fields, Grant, Server, Source};
    use lince_laboratory::geist::site::context::{Host,Question};
    use std::sync::mpsc::RecvTimeoutError;
    let prepared = now_ns();
    let doc = lince_scene::doc::grid(100_000,16);
    let principal = "display-workflow";
    let mut server = Server::new(1.);
    server.grant(&doc,principal,Grant::new([Source::Local],Fields::ALL));
    let mut host = Host::new(principal);
    let setup_ns = now_ns()-prepared;
    let mut queries = Vec::with_capacity(512);
    ready.send(()).map_err(|_|"Driver detached")?;
    start.recv().map_err(|_|"Driver ended before Mixed")?;
    let mut due = now_ns();
    let mut missed = 0;
    const PERIOD: u64 = 50_000_000;
    loop {
        match start.recv_timeout(Duration::from_nanos(due.saturating_sub(now_ns()))) {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) => return Err("Unexpected second Mixed interval".into()),
        }
        if queries.len()==4096 { return Err("Regional query evidence overflow".into()); }
        let began = now_ns();
        // A different task identity forces a fresh authorized traversal and
        // page. Keep selection, geometry, grant, budget and prompt constant.
        let mut task = [7;32];
        task[..8].copy_from_slice(&(queries.len() as u64).to_le_bytes());
        let q = Question {task,objectives:"Check clearance",tools:b"Inspect",
            images:&[],cap:32768,token_limit:33024,reply_tokens:256};
        let bounds = Bounds { min:[0.;3],max:[3.5,0.,3.5] };
        let candidates = host.stats.candidates;
        let capture = host.capture(&server,&doc,bounds,1,q,|b|Some(b.len()))?;
        let finished = now_ns();
        queries.push([due,began,finished,host.stats.candidates-candidates,
            capture.read.members.len() as u64,capture.page.encoded.len() as u64]);
        due += PERIOD;
        while due<finished { due+=PERIOD; missed+=1; }
    }
    Ok(json!({"population":100000,"setup_ns":setup_ns,"period_ns":PERIOD,
        "queries":queries,"missed":missed,"cache_hits":host.stats.cache_hits}))
}

impl Run<'_> {
    fn swaps(&mut self,buttons:&[Target;2], count:usize, last:&mut u64) -> Result<Vec<[u64;7]>,String> {
        let mut rows = Vec::with_capacity(count);
        for i in 0..count {
            let alternate = i%2==0;
            let prior = *last;
            let began = now_ns();
            let _ = self.click(&buttons[i%2],false)?;
            let (turn,picture) = self.until(|run| {
                find::ask(run.poster()?,move |w|timeline::selected(w,alternate,prior))?
            })?;
            let serial = self.until(|run| {
                let (reply,rx) = std::sync::mpsc::channel();
                run.send(StageCtl::ProbeScale {reply});
                let probe = rx.recv_timeout(Duration::from_secs(5)).map_err(|_|"No Stage view")?;
                probe.views.iter().find_map(|(_,serial,_,v)|
                    Arc::ptr_eq(&v.instances,&picture.instances).then_some(*serial)
                ).ok_or_else(||"Expected a fresh submission of the selected geometry".into())
            })?;
            *last = turn;
            let triangles = picture.instances.iter().map(|v| v.mesh.indices.len() as u64/3).sum();
            rows.push([began,turn,serial,now_ns(),u64::from(alternate),picture.instances.len() as u64,triangles]);
        }
        Ok(rows)
    }

    fn workflow(&mut self) -> Told {
        let info = find::ask(self.poster()?,timeline::info)??;
        let buttons = ["alternate","main"].map(|key|Target {
            role:Some(Role::Button),name:info[key].as_str().unwrap_or_default().to_owned(),
            nth:None,within:Some("Laboratory".into()),
        });
        let n = if short() { 4 } else { 100 };
        let mut last = 0;
        let result = thread::scope(|scope| -> Result<Value,String> {
            let (ready,rx) = std::sync::mpsc::sync_channel(1);
            let (start,go) = std::sync::mpsc::sync_channel(0);
            let worker = scope.spawn(move ||regional_reads(ready,go));
            let result = (|| -> Result<_,String> {
                rx.recv_timeout(Duration::from_secs(60)).map_err(|_|"Regional setup failed")?;
                let cold = self.swaps(&buttons,2,&mut last)?;
                thread::sleep(Duration::from_millis(250));
                let warm = self.swaps(&buttons,n,&mut last)?;
                thread::sleep(Duration::from_millis(250));
                start.send(()).map_err(|_|"Missing regional worker")?;
                let mixed = self.swaps(&buttons,n,&mut last)?;
                thread::sleep(Duration::from_millis(250));
                Ok((cold,warm,mixed))
            })();
            drop(start);
            let load = worker.join().map_err(|_|"Regional worker panicked")?;
            let (cold,warm,mixed) = result?;
            let load = load?;
            Ok(json!({"info":info,"cold":cold,"warm":warm,"mixed":mixed,"load":load}))
        })?;
        Ok(Some(result))
    }
}
