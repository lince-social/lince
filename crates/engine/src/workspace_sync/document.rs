//! The tiny model document a hosted workspace refers to (stage 010, task 02.T06): who the
//! workspace's existing policy admits to it, and as what.
//!
//! The workspace keeps a reference to its document ([`Layout::document`]), never its graph:
//! the document lives on its own store (`lince_journal::model`), whose host compiles a grant
//! per principal, schema and epoch from the role decided here. An identified person is
//! checked exactly as the workspace's other requests are, through its viewers, editors and
//! managers, its required capabilities and the person's permissions, and always as that
//! actor: no remote principal takes the trusted local path (an actor of `None`). A restricted
//! visitor, with no person behind it, is admitted only when the policy turns visitors on.

use super::*;

/// Who asks to join a workspace's tiny document, as the transport authenticated it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentPrincipal {
    /// An identified person: their actor's uid.
    Identified(String),
    /// A restricted visitor, with no person behind it.
    Visitor,
}

/// What the workspace's policy lets a principal do with its tiny document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DocumentRole {
    /// Reads the public projection; writes nothing.
    Visitor,
    /// Reads everything; writes nothing.
    Viewer,
    /// Reads everything; writes within the workspace's editors' reach.
    Editor,
    /// Reads and writes everything, and changes who is admitted.
    Manager,
}

/// A principal's role, with the workspace revision it was decided at: a grant compiled from it
/// stands while the workspace stays at that revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentAccess {
    pub role: DocumentRole,
    pub epoch: i64,
    /// The document the workspace refers to, if it refers to one.
    pub document: Option<String>,
}

/// The longest document reference.
const MAX_REFERENCE: usize = 64;

/// Whether `reference` is a document id a layout may hold: letters, digits and underscores.
pub(super) fn reference_valid(reference: Option<&str>) -> bool {
    reference.is_none_or(|r| {
        !r.is_empty()
            && r.len() <= MAX_REFERENCE
            && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

impl Engine {
    /// Local hosting requires the same permissions as managing this workspace.
    /// Remote connections must always use `workspace_document_access`.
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

    /// The role the policy of `workspace` gives `principal` on its tiny document, decided now.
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
