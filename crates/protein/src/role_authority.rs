//! Role policy composition and the Record read scope it grants.

mod policies;

pub use policies::policies_for_on;

use crate::{
    Protein, ProteinError, Source,
    authority::{Operation, RolePolicy},
    matching_records_for,
    record_schema::predicates_require_body,
};
use serde_json::{from_value, to_string};
use std::collections::{BTreeSet, HashSet};
use store::{
    Store,
    auth::{role_permission_keys_by_id, role_permission_keys_by_id_on},
    person_roles::{ids, ids_on},
    role_policies,
    sqlx::{Error::Protocol, SqliteConnection, query_scalar},
    visibility::{role_targets, role_targets_on},
    vocabulary::feature_binding,
};

const READ_PERMISSION: &str = "record:read";

/// Resolves the Role policy for a Person and an optional mutation.
///
/// # Errors
/// Returns an error if the Roles or their policies cannot be read.
pub async fn policy_for(
    store: &Store,
    person: &str,
    operation: Option<Operation>,
) -> Result<Option<RolePolicy>, ProteinError> {
    policy_for_on(&mut *store.pool.acquire().await?, person, operation).await
}

/// Resolves a Role policy on a caller-owned connection.
///
/// # Errors
/// Returns an error if the Roles or their policies cannot be read.
pub async fn policy_for_on(
    connection: &mut SqliteConnection,
    person: &str,
    operation: Option<Operation>,
) -> Result<Option<RolePolicy>, ProteinError> {
    let [policy] = policies_for_on(connection, person, [operation]).await?;
    Ok(policy)
}

/// Returns Records admitted by any of the Person's Roles with read permission.
///
/// # Errors
/// Returns an error if membership, visibility, or policy evaluation fails.
pub async fn readable(store: &Store, person: &str) -> Result<HashSet<String>, ProteinError> {
    let pool = &store.pool;
    let mut result = HashSet::new();
    for role in ids(pool, person).await? {
        if !role_permission_keys_by_id(pool, role)
            .await?
            .iter()
            .any(|key| key == READ_PERMISSION)
        {
            continue;
        }
        let policy: Option<RolePolicy> = role_policies::get(pool, role)
            .await?
            .and_then(|row| row.policy)
            .map(|raw| from_value(raw).map_err(|error| Protocol(error.to_string())))
            .transpose()?;
        let ceiling = role_targets(pool, person, role).await?;
        if let Some(policy) = policy {
            let query = Protein {
                source: Source::Record,
                filter: vec![policy.read],
                fields: None,
                include: Default::default(),
                aggregate: None,
                order: Vec::new(),
                limit: None,
            };
            let roots = matching_records_for::<Option<String>>(
                store,
                &query,
                Some(&ceiling),
                Some(person),
                predicates_require_body(&query.filter),
            )
            .await?
            .into_iter()
            .map(|record| record.uid)
            .collect::<Vec<_>>();
            // Read rules select taggable Records; their threads and messages follow them.
            result.extend(with_conversations(store, &roots, &ceiling).await?);
        } else {
            result.extend(ceiling);
        }
    }
    Ok(result)
}

/// Adds to admitted Records the threads attached to them and the messages in those threads,
/// as far as each lies within the visibility ceiling. Read rules and personal read filters
/// select taggable Records; a conversation is as visible as the Record it belongs to.
///
/// # Errors
/// Returns an error if the conversation features or assertions cannot be read.
pub(crate) async fn with_conversations(
    store: &Store,
    roots: &[String],
    ceiling: &HashSet<String>,
) -> Result<HashSet<String>, ProteinError> {
    // The concepts each feature accepts, not `feature_read`'s `feature:` selector token, which
    // since 1883ec2b1 matched no stored assertion, so no conversation was ever admitted.
    let mut accepted = Vec::new();
    for feature in ["thread", "message"] {
        let binding = feature_binding(&store.pool, feature).await?;
        let mut concepts = binding.concept_uids;
        concepts.push(binding.write_concept_uid);
        accepted.push(to_string(&concepts).map_err(|error| Protocol(error.to_string()))?);
    }
    let [threads, messages] = <[String; 2]>::try_from(accepted)
        .map_err(|_| Protocol("conversation features are incomplete".into()))?;
    let roots = to_string(roots).map_err(|error| Protocol(error.to_string()))?;
    let ceiling = to_string(ceiling).map_err(|error| Protocol(error.to_string()))?;
    Ok(query_scalar::<_, String>(
        "WITH RECURSIVE admitted(uid) AS (
             SELECT value FROM json_each(?)
             UNION
             SELECT a.subject_uid FROM record_assertion a JOIN admitted parent ON a.object_uid = parent.uid
             JOIN record child ON child.uid = a.subject_uid
             WHERE a.retracted_at IS NULL AND child.deleted_at IS NULL
               AND a.subject_uid IN (SELECT value FROM json_each(?))
               AND ((child.kind = 'thread' AND a.predicate_uid IN (SELECT value FROM json_each(?)))
                    OR (child.kind = 'message' AND a.predicate_uid IN (SELECT value FROM json_each(?))))
         ) SELECT uid FROM admitted",
    )
    .bind(roots)
    .bind(ceiling)
    .bind(threads)
    .bind(messages)
    .fetch_all(&store.pool)
    .await?
    .into_iter()
    .collect())
}

/// Lists the Record visibility targets of the Person's read-capable Roles.
///
/// # Errors
/// Returns an error if membership, permissions, or visibility cannot be read.
pub async fn visibility_ceiling(
    store: &Store,
    person: &str,
) -> Result<BTreeSet<String>, ProteinError> {
    visibility_ceiling_on(&mut *store.pool.acquire().await?, person).await
}

/// Lists Role visibility targets on a caller-owned connection.
///
/// # Errors
/// Returns an error if membership, permissions, or visibility cannot be read.
pub async fn visibility_ceiling_on(
    connection: &mut SqliteConnection,
    person: &str,
) -> Result<BTreeSet<String>, ProteinError> {
    let mut result = BTreeSet::new();
    for role in ids_on(connection, person).await? {
        if role_permission_keys_by_id_on(connection, role)
            .await?
            .iter()
            .any(|key| key == READ_PERMISSION)
        {
            result.extend(role_targets_on(connection, person, role).await?);
        }
    }
    Ok(result)
}
