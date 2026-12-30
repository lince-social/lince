use super::*;

pub(super) struct Opened {
    pub connection: transport::mcp::Connection,
    project_owner: Option<String>,
}

impl Host {
    pub(super) fn thread_tools(
        &self,
        native: &transport::native::NativeTools,
        project: Option<&fiote::config::Project>,
        workspace: Option<&str>,
    ) -> Result<(Registry, skills::Library, ProjectScope), String> {
        let context = native.context();
        let library = skills::Library::load(&self.directory, &context.record)?;
        let (mut tools, scope) = if let Some(project) = project {
            let scope = self.turn_scope(&context.record, &context.thread, project)?;
            (Registry::for_scoped_thread_project(project, scope)?, scope)
        } else {
            (Registry::default(), ProjectScope::Folder)
        };
        if project.is_some_and(|p| p.policy.goal == fiote::config::ProjectGoal::Investigate) {
            tools.retain(|name| library.permits(name));
        } else {
            library.register(native, &mut tools, workspace);
        }
        Ok((tools, library, scope))
    }

    pub(super) async fn close_tools_for(&self, record: &str, thread: Option<&str>) {
        let closed = {
            let mut connections = self.connections.lock().await;
            let keys: Vec<_> = connections
                .iter()
                .filter(|((id, fiote), open)| match thread {
                    Some(thread) => id == thread && fiote == record,
                    None => fiote == record || open.project_owner.as_deref() == Some(record),
                })
                .map(|(key, _)| key.clone())
                .collect();
            keys.into_iter()
                .filter_map(|key| connections.remove(&key))
                .collect::<Vec<_>>()
        };
        for open in closed {
            open.connection.close().await;
        }
    }

    pub(super) async fn tool_connections(
        &self,
        record: &str,
    ) -> Vec<fiote::config::ToolConnection> {
        let mut connections = self.connections.lock().await;
        connections.retain(|_, open| !open.connection.is_closed());
        connections
            .iter()
            .filter(|((_, fiote), _)| fiote == record)
            .map(|((thread, _), open)| fiote::config::ToolConnection {
                thread: thread.clone(),
                url: open.connection.url.clone(),
                token: open.connection.token.clone(),
            })
            .collect()
    }

    pub(super) async fn open_tools(&self, record: &str, thread: &str) -> Result<(), String> {
        self.engine
            .access_scope(true, async {
                self.open_tools_inner(record, thread)
                    .await
                    .map_err(engine::EngineError::Consequence)
            })
            .await
            .map_err(words)
    }

    async fn open_tools_inner(&self, record: &str, thread: &str) -> Result<(), String> {
        if !self
            .record_threads(record)
            .await?
            .iter()
            .any(|row| row.uid == thread)
            && self.conversation_fiote(record, thread).await?.as_deref() != Some(record)
        {
            return Err("This thread does not belong to this Fiote Record.".into());
        }
        self.prepare(record).await?;
        let mut connections = self.connections.lock().await;
        connections.retain(|_, open| !open.connection.is_closed());
        if connections.contains_key(&(thread.to_string(), record.to_string())) {
            return Ok(());
        }
        if connections.len() >= 8 {
            return Err(
                "Close an agent tool connection before opening another; eight are already open."
                    .into(),
            );
        }
        let (context, who) = self
            .engine
            .access_scope(true, async {
                let person = self
                    .record(record)
                    .await
                    .map_err(engine::EngineError::Consequence)?;
                let thread_row = self
                    .record(thread)
                    .await
                    .map_err(engine::EngineError::Consequence)?;
                if thread_row.kind != RecordKind::Thread.as_str() {
                    return Err(engine::EngineError::Consequence(
                        "Choose a thread for the agent connection.".into(),
                    ));
                }
                let predicate = store::concepts::resolve(&self.engine.store.pool, "thread-of")
                    .await?
                    .ok_or_else(|| {
                        engine::EngineError::Consequence(
                            "This thread is not linked to a Record.".into(),
                        )
                    })?;
                let parents = store::assertions::objects_from_subject(
                    &self.engine.store.pool,
                    thread,
                    &predicate,
                )
                .await?;
                if !parents.iter().any(|parent| parent.uid == record)
                    && self
                        .conversation_fiote(record, thread)
                        .await
                        .map_err(engine::EngineError::Consequence)?
                        .as_deref()
                        != Some(record)
                {
                    return Err(engine::EngineError::Consequence(
                        "This thread does not belong to this Fiote Record.".into(),
                    ));
                }
                let author = record.to_string();
                if self
                    .load(record)
                    .map_err(engine::EngineError::Consequence)?
                    .is_none()
                {
                    save(
                        &self
                            .path(record)
                            .map_err(engine::EngineError::Consequence)?,
                        &Configuration {
                            author: author.clone(),
                            settings: Settings::default(),
                            agent: None,
                        },
                    )
                    .map_err(engine::EngineError::Consequence)?;
                }
                if person.kind != RecordKind::Person.as_str() {
                    return Err(engine::EngineError::Consequence(
                        "The agent author is not a Person Record.".into(),
                    ));
                }
                Ok((
                    transport::native::Context {
                        agent: author,
                        record: record.into(),
                        thread: thread.into(),
                    },
                    person.head,
                ))
            })
            .await
            .map_err(words)?;
        let instructions = self.session_instructions(record, thread).await?;
        let native = transport::Session::local(
            self.engine.clone(),
            Arc::new(transport::LaneHub::new()),
            nucleus::new_uid("agent-tools"),
        )
        .into_native_tools(context)
        .with_instructions(instructions)
        .with_fiote_service(Arc::new(self.clone()))
        .for_mcp_thread();
        let (project, project_owner) = self.project_with_owner(record, thread).await?.unzip();
        let (registry, _, _) =
            self.thread_tools(&native, project.as_ref(), Some(&format!("{who} via MCP")))?;
        if registry.definitions().is_empty() {
            return Err("No tools are enabled for this Fiote.".into());
        }
        let connection = transport::mcp::Connection::open_with_tools(native, registry).await?;
        connections.insert(
            (thread.into(), record.into()),
            Opened {
                connection,
                project_owner,
            },
        );
        Ok(())
    }
}
