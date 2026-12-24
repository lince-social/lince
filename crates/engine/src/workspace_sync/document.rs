use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentPrincipal {
    Identified(String),
    Visitor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DocumentRole {
    Visitor,
    Viewer,
    Editor,
    Manager,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentAccess {
    pub role: DocumentRole,
    pub epoch: i64,
    pub document: Option<String>,
}

const MAX_REFERENCE: usize = 64;

pub(super) fn reference_valid(reference: Option<&str>) -> bool {
    reference.is_none_or(|r| {
        !r.is_empty()
            && r.len() <= MAX_REFERENCE
            && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

impl Engine {
    pub async fn workspace_document_host(
        &self,
        workspace: &str,
    ) -> Result<DocumentAccess, EngineError> {
        let mut tx = self.store.pool.begin().await?;
        self.require_login_on(&mut tx).await?;
        let hosted = load(&mut tx, workspace).await?;
        self.workspace_required_on(&mut tx, None, &hosted).await?;
        self.workspace_permission_on(&mut tx, None, &hosted, "workspace:access_control")
            .await?;
        tx.commit().await?;
        Ok(DocumentAccess {
            role: DocumentRole::Manager,
            epoch: hosted.revision,
            document: hosted.layout.document,
        })
    }

    pub async fn workspace_document_access(
        &self,
        principal: &DocumentPrincipal,
        workspace: &str,
    ) -> Result<DocumentAccess, EngineError> {
        let mut tx = self.store.pool.begin().await?;
        self.require_login_on(&mut tx).await?;
        let hosted = load(&mut tx, workspace).await?;
        let role = match principal {
            DocumentPrincipal::Visitor => {
                if !hosted.policy.visitors {
                    return Err(EngineError::Forbidden(
                        "This workspace admits no visitors".into(),
                    ));
                }
                DocumentRole::Visitor
            }
            DocumentPrincipal::Identified(actor) => {
                let actor = Some(actor.as_str());
                self.workspace_required_on(&mut tx, actor, &hosted).await?;
                if self
                    .workspace_permission_on(&mut tx, actor, &hosted, "workspace:access_control")
                    .await
                    .is_ok()
                {
                    DocumentRole::Manager
                } else if self
                    .workspace_permission_on(&mut tx, actor, &hosted, "workspace:update")
                    .await
                    .is_ok()
                {
                    DocumentRole::Editor
                } else {
                    DocumentRole::Viewer
                }
            }
        };
        tx.commit().await?;
        Ok(DocumentAccess {
            role,
            epoch: hosted.revision,
            document: hosted.layout.document.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::reference_valid;

    #[test]
    fn a_document_reference_is_a_short_plain_id() {
        assert!(reference_valid(None));
        assert!(reference_valid(Some("01JDOCUMENT0000000000000000")));
        assert!(reference_valid(Some("doc_01J")));
        assert!(!reference_valid(Some("")));
        assert!(!reference_valid(Some("../elsewhere")));
        assert!(!reference_valid(Some(&"a".repeat(65))));
    }
}
