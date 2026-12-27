use super::*;

const FORMAT: &str = "lince.workspace.listing.v1";
const MAX_TEMPLATE: usize = 262144;

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ListingTarget {
    Hosted { workspace: String },
    Template { record: String },
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Listing {
    pub uid: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    pub target: ListingTarget,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    format: String,
    organ: String,
    description: String,
    target: ListingTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template_hash: Option<String>,
}

pub(crate) struct ListingProof {
    listing: Listing,
    expected: String,
}

fn unavailable() -> EngineError {
    invalid("The listing or its destination is unavailable.")
}

async fn organ_on(tx: &mut Transaction<'_, Sqlite>) -> Result<String, EngineError> {
    store::sqlx::query_scalar(
        "SELECT uid FROM record WHERE slug='local-organ' AND kind='organ' AND deleted_at IS NULL",
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(unavailable)
}

impl Engine {
    async fn read_catalog_on(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        actor: Option<&str>,
        record: &str,
    ) -> Result<(String, String), EngineError> {
        if !nucleus::valid_uid(record, "r") {
            return Err(unavailable());
        }
        let graph = crate::access::policy_graph_on(tx, &[record.to_owned()])
            .await
            .map_err(crate::record_policy::denied)?;
        if !self.readable_on(tx, actor, &graph).await?.contains(record) {
            return Err(unavailable());
        }
        store::sqlx::query_as("SELECT head,body FROM record WHERE uid=? AND kind='plain' AND deleted_at IS NULL AND replica_root IS NULL AND organ_uid=(SELECT uid FROM record WHERE slug='local-organ' AND kind='organ' AND deleted_at IS NULL) AND length(CAST(body AS BLOB))<=?")
            .bind(record).bind(MAX_TEMPLATE as i64).fetch_optional(&mut **tx).await?.ok_or_else(unavailable)
    }

    async fn listing_target_on(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        actor: Option<&str>,
        target: &ListingTarget,
        publish: bool,
    ) -> Result<(Value, Option<String>), EngineError> {
        self.require_login_on(tx).await?;
        self.require_permission_on(tx, actor, "workspace:read")
            .await?;
        match target {
            ListingTarget::Hosted { workspace } => {
                if !nucleus::valid_uid(workspace, "workspace") {
                    return Err(unavailable());
                }
                let hosted = load(tx, workspace).await.map_err(|_| unavailable())?;
                self.workspace_admission_on(tx, actor, &hosted)
                    .await
                    .map_err(|_| unavailable())?;
                if publish {
                    self.workspace_permission_on(tx, actor, &hosted, "workspace:access_control")
                        .await?;
                }
                Ok((
                    json!({"workspace":workspace,"name":hosted.name,"revision":hosted.revision}),
                    None,
                ))
            }
            ListingTarget::Template { record } => {
                if publish {
                    self.require_permission_on(tx, actor, "workspace:create")
                        .await?;
                    self.require_permission_on(tx, actor, "workspace:access_control")
                        .await?;
                }
                let (_, source) = self.read_catalog_on(tx, actor, record).await?;
                let hash = nucleus::json::sha256_hex(&source)?;
                let (_, template) = nucleus::canvas::declaration::Template::read(source, |_| {
                    Err("Use a single portable template Record.".into())
                })
                .map_err(|_| unavailable())?;
                if template.inputs().is_empty() {
                    let definition = template
                        .bind(&Default::default())
                        .map_err(|_| unavailable())?;
                    if nucleus::canvas::declaration::Template::rebind(&definition)
                        .map_err(|_| unavailable())?
                        != template
                    {
                        return Err(unavailable());
                    }
                }
                Ok((
                    json!({"template":record,"name":template.name(),"inputs":template.inputs()}),
                    Some(hash),
                ))
            }
        }
    }

    async fn listing_on(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        actor: Option<&str>,
        listing: &Listing,
    ) -> Result<(crate::record_creation::Draft, Value), EngineError> {
        self.require_login_on(tx).await?;
        self.require_permission_on(tx, actor, "record:create")
            .await?;
        if !nucleus::valid_uid(&listing.uid, "r")
            || !name_valid(&listing.title)
            || listing.description.len() > 4096
            || listing.tags.len() > 40
            || listing.tags.iter().collect::<BTreeSet<_>>().len() != listing.tags.len()
            || listing.tags.iter().any(|tag| !nucleus::valid_uid(tag, "r"))
        {
            return Err(invalid(
                "Use a short public title and description and up to 40 distinct readable tag UIDs.",
            ));
        }
        if !listing.tags.is_empty() {
            let graph = crate::access::policy_graph_on(tx, &listing.tags)
                .await
                .map_err(crate::record_policy::denied)?;
            let readable = self.readable_on(tx, actor, &graph).await?;
            if listing.tags.iter().any(|tag| !readable.contains(tag)) {
                return Err(invalid("Choose readable tags."));
            }
        }
        let (destination, template_hash) = self
            .listing_target_on(tx, actor, &listing.target, true)
            .await?;
        let link = Link {
            format: FORMAT.into(),
            organ: organ_on(tx).await?,
            description: listing.description.clone(),
            target: listing.target.clone(),
            template_hash,
        };
        let draft = crate::record_creation::Draft {
            uid: listing.uid.clone(),
            head: listing.title.trim().into(),
            body: serde_json::to_string(&link)?,
            assertions: listing
                .tags
                .iter()
                .map(|tag| crate::record_creation::Assertion {
                    predicate: tag.clone(),
                    object: None,
                    quantity: None,
                    unit: None,
                })
                .collect(),
            ..Default::default()
        };
        draft.validate()?;
        let proof = nucleus::json::sha256_hex(&(actor, &draft, &destination))?;
        Ok((
            draft,
            json!({"listing":listing,"destination":destination,"proof":proof}),
        ))
    }

    pub(super) async fn preview_listing(
        &self,
        actor: Option<&str>,
        listing: &Listing,
    ) -> Result<Value, EngineError> {
        let mut tx = self.store.pool.begin().await?;
        let (_, preview) = self.listing_on(&mut tx, actor, listing).await?;
        tx.commit().await?;
        Ok(preview)
    }

    pub(super) async fn publish_listing(
        &self,
        actor: Option<&str>,
        listing: Listing,
        expected: String,
    ) -> Result<ActionOutcome, EngineError> {
        let proof = ListingProof { listing, expected };
        let mut tx = self.store.pool.begin().await?;
        let draft = self.check_listing_on(&mut tx, actor, &proof).await?;
        tx.commit().await?;
        let mut outcome = self
            .create_record_draft_checked(
                draft,
                nucleus::RecordKind::Plain,
                None,
                actor.map(str::to_owned),
                nucleus::execution::now(),
                Some(&proof),
            )
            .await?;
        outcome.data = Some(json!({"state":"listed","record":outcome.created}));
        Ok(outcome)
    }

    pub(crate) async fn check_listing_on(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        actor: Option<&str>,
        proof: &ListingProof,
    ) -> Result<crate::record_creation::Draft, EngineError> {
        let (draft, preview) = self.listing_on(tx, actor, &proof.listing).await?;
        if preview["proof"] != proof.expected {
            return Err(stale());
        }
        Ok(draft)
    }

    pub(super) async fn open_listing(
        &self,
        actor: Option<&str>,
        record: &str,
    ) -> Result<Value, EngineError> {
        let mut tx = self.store.pool.begin().await?;
        self.require_login_on(&mut tx).await?;
        let (title, body) = self.read_catalog_on(&mut tx, actor, record).await?;
        let link: Link = serde_json::from_str(&body).map_err(|_| unavailable())?;
        if link.format != FORMAT || link.organ != organ_on(&mut tx).await? {
            return Err(unavailable());
        }
        let (destination, hash) = self
            .listing_target_on(&mut tx, actor, &link.target, false)
            .await?;
        if hash != link.template_hash {
            return Err(unavailable());
        }
        tx.commit().await?;
        Ok(
            json!({"record":record,"title":title,"description":link.description,"destination":destination}),
        )
    }
}
