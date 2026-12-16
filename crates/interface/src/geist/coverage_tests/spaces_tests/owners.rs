use super::*;
use crate::adapter::{AdapterLink, RingOut, rows::Interner, runs::Outcome};
use lince_spaces::{drawing, visibility::model as visibility};

pub(super) struct Private {
    link: AdapterLink,
    rx: rtrb::Consumer<Envelope>,
    pub engine: Arc<engine::Engine>,
    pub contact: String,
    pub record: String,
    drawing: u64,
}

impl Private {
    pub async fn new(dir: &Path) -> Self {
        use engine::actions::Action;
        let mut engine = engine::Engine::open_memory().await.unwrap();
        engine.file_grants = engine::file_grants::FileGrants::with_data_folder(dir.join("files"));
        let engine = Arc::new(engine);
        ::store::seed::seed(&engine.store.pool, &[]).await.unwrap();
        ::store::organs::ensure_local(&engine.store.pool, "http://local.invalid")
            .await
            .unwrap();
        let contact = nucleus::new_uid("r");
        ::store::organs::add_contact(
            &engine.store.pool,
            &contact,
            None,
            "Offline",
            "http://offline.invalid",
            1,
        )
        .await
        .unwrap();
        let record = engine
            .act(
                Action::CreateRecord {
                    slug: None,
                    kind: nucleus::RecordKind::Plain,
                    head: "Trial".into(),
                    body: String::new(),
                    quantity: 0.,
                },
                None,
            )
            .await
            .unwrap()
            .created
            .unwrap();
        let cell = cell::CellRuntime {
            store: engine.store.clone(),
            engine: engine.clone(),
            lanes: Arc::new(cell::LaneHub::new()),
            wire: Arc::new(tokio::sync::RwLock::new(None)),
            speech: None,
            commands: Default::default(),
            information: None,
            fiote: None,
        };
        // A practice namespace disables physical location acquisition. The
        // providers and tile server start offline. No Wire service is started.
        let mut ids = Interner::in_cell("private-space".into(), Default::default());
        let drawing = ids.id(&record);
        let (tx, rx) = rtrb::RingBuffer::new(4096);
        let link = crate::adapter::start_at(
            &tokio::runtime::Handle::current(),
            cell,
            Box::new(RingOut::new(tx, Box::new(|| {}))),
            Arc::new(Mutex::new(ids)),
            Some(dir.to_owned()),
        );
        Self {
            link,
            rx,
            engine,
            record,
            contact,
            drawing,
        }
    }

    pub async fn send(&mut self, id: u64, spec: Arc<str>, stream: bool) -> Outcome {
        self.link
            .requests
            .send(Bus::Run {
                id,
                spec,
                record: None,
            })
            .unwrap();
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                while let Ok(row) = self.rx.pop() {
                    match row.body {
                        Body::Receipt(Receipt::Done { id: n, result }) if n == id => return result,
                        // Parsing can reject a request before a Run exists.
                        // This refusal uses the ordinary mutation receipt.
                        Body::Receipt(Receipt::Mutation {
                            id: n,
                            result: Err(reason),
                        }) if n == id => {
                            return Err(reason);
                        }
                        Body::Receipt(Receipt::Stopped { id: n, .. }) if n == id => {
                            return Err("Private Space request stopped".into());
                        }
                        Body::Progress { id: n, progress } if stream && n == id => {
                            if let Some(data) = progress.partial {
                                self.link.requests.send(Bus::Stop { id }).unwrap();
                                return Ok(Some(data));
                            }
                        }
                        _ => {}
                    }
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("Private Space request {id} timed out"))
    }

    pub async fn complete(&mut self, w: &mut World, id: u64, spec: Arc<str>) -> Reply {
        let result = self.send(id, spec, false).await;
        let reply = result
            .clone()
            .expect("Space request failed")
            .expect("Space returned no data");
        respond(w, id, result);
        reply
    }

    // Drawing and visibility are native projections of two existing
    // operations each. Exercise their conversions and the saved readback.
    pub async fn shared(&mut self) {
        let spec = |cmd| {
            format!(
                "{}{}",
                drawing::PREFIX,
                serde_json::to_string::<drawing::Command>(&cmd).unwrap()
            )
        };
        let picture = drawing::Drawing {
            width: 80,
            height: 64,
            strokes: vec![drawing::Stroke {
                width: 1.,
                points: vec![[1., 1.], [20., 10.]],
                color: [180, 20, 40, 255],
            }],
        };
        let too_short = drawing::Drawing {
            height: 63,
            ..picture.clone()
        };
        let error = too_short.validate().unwrap_err();
        let refused = spec(drawing::Command::Put {
            record: self.drawing,
            format: drawing::Format::Drawing,
            drawing: too_short,
        });
        assert_eq!(
            self.send(900, refused.into(), false).await.err().as_deref(),
            Some(error.as_str())
        );
        picture.validate().unwrap();
        let put = spec(drawing::Command::Put {
            record: self.drawing,
            format: drawing::Format::Drawing,
            drawing: picture.clone(),
        });
        let result = self.send(901, put.into(), false).await.unwrap().unwrap();
        let drawing::Asset::Stored(source) = result.get::<drawing::Asset>().unwrap() else {
            panic!("no drawing")
        };
        let get = spec(drawing::Command::Get(source.clone()));
        let reply = crate::adapter::runs::run_for_test(self.engine.clone(), 902, &get)
            .await
            .unwrap()
            .unwrap();
        let drawing::Asset::Drawing(data, png) = reply.get::<drawing::Asset>().unwrap() else {
            panic!("wrong drawing")
        };
        assert_eq!(data, &picture);
        assert!(!png.is_empty());
        let malformed = spec(drawing::Command::Get("untrusted".into()));
        assert!(
            crate::adapter::runs::run_for_test(self.engine.clone(), 903, &malformed)
                .await
                .is_err()
        );
        let spec = |cmd| {
            format!(
                "{}{}",
                visibility::PREFIX,
                serde_json::to_string::<visibility::Request>(&cmd).unwrap()
            )
        };
        let context = spec(visibility::Request::Context {
            record_uid: self.record.clone(),
            data: visibility::Data::Record,
        });
        let data = crate::adapter::runs::run_for_test(self.engine.clone(), 904, &context)
            .await
            .unwrap()
            .unwrap();
        let draft = data.get::<Arc<visibility::Context>>().unwrap();
        assert_eq!(draft.record_uid, self.record);
        let save = spec(visibility::Request::Save {
            record_uid: self.record.clone(),
            data: visibility::Data::Record,
            expected_revision: draft.saved.as_ref().map_or(0, |saved| saved.revision),
            policy: visibility::Policy::default(),
        });
        let data = crate::adapter::runs::run_for_test(self.engine.clone(), 905, &save)
            .await
            .unwrap()
            .unwrap();
        assert!(
            data.get::<Arc<visibility::Context>>()
                .unwrap()
                .saved
                .is_some()
        );
        assert!(
            crate::adapter::runs::run_for_test(self.engine.clone(), 906, &save)
                .await
                .is_err()
        );
    }
}
