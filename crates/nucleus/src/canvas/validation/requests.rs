use std::collections::BTreeSet;

use crate::valid_uid;

use super::{
    super::{Geometry, MAX_PLACEMENTS, Mutation, Request},
    bounded, placement_id, request_identifier, workspace_id, workspace_name,
};

impl Mutation {
    pub fn operations(&self) -> &[Self] {
        match self {
            Self::Batch { mutations } => mutations,
            single => std::slice::from_ref(single),
        }
    }

    pub fn operations_mut(&mut self) -> &mut [Self] {
        match self {
            Self::Batch { mutations } => mutations,
            single => std::slice::from_mut(single),
        }
    }

    pub(in crate::canvas) fn validate_operations(&self) -> Result<(), String> {
        let operations = self.operations();
        if operations.is_empty() || operations.len() > MAX_PLACEMENTS {
            return Err("Submit 1–256 canvas operations.".into());
        }
        let creation = matches!(operations.first(), Some(Self::CreateWorkspace { .. }));
        let mut allocated = BTreeSet::new();
        for (index, mutation) in operations.iter().enumerate() {
            if creation && index > 0 {
                use super::super::declaration::CREATED;
                match mutation {
                    Mutation::AddWithMetadata {
                        workspace: CREATED,
                        placement,
                        ..
                    } => {
                        if !allocated.insert(placement) {
                            return Err("Duplicate placement in copy.".into());
                        }
                    }
                    Mutation::SetTiling {
                        workspace: CREATED,
                        layout: Some(layout),
                    } if layout.members().all(|id| allocated.contains(id)) => {}
                    Mutation::SetEnvironment {
                        workspace: CREATED, ..
                    }
                    | Mutation::SetDynamics {
                        workspace: CREATED, ..
                    }
                    | Mutation::SetTheme {
                        workspace: CREATED, ..
                    }
                    | Mutation::DefineTheme {
                        workspace: CREATED, ..
                    }
                    | Mutation::SetToken {
                        workspace: CREATED,
                        placement: None,
                        ..
                    } => {}
                    Mutation::Group { placements, .. }
                        if placements.iter().all(|id| allocated.contains(id)) => {}
                    _ => {
                        return Err(
                            "Workspace creation only accepts new items and local appearance."
                                .into(),
                        );
                    }
                }
            } else if !creation
                && matches!(self, Self::Batch { .. })
                && matches!(
                    mutation,
                    Self::CreateFrom { .. }
                        | Self::OwnerEdit { .. }
                        | Self::CreateWorkspace { .. }
                        | Self::SwitchWorkspace { .. }
                        | Self::RemoveWorkspace { .. }
                        | Self::Undo { .. }
                        | Self::UndoChanges { .. }
                )
            {
                return Err("Submit workspace lifecycle changes and undo separately.".into());
            }
            mutation.validate_operation()?;
        }
        Ok(())
    }

    fn validate_operation(&self) -> Result<(), String> {
        let mutation = self;
        match mutation {
            Mutation::Batch { .. } => return Err("Canvas batches cannot be nested.".into()),
            Mutation::OwnerEdit { workspace, .. } => workspace_id(*workspace)?,
            Mutation::CreateFrom { source } => {
                if source.is_empty() || source.len() > super::super::MAX_BYTES {
                    return Err("Provide a bounded workspace definition.".into());
                }
            }
            Mutation::SetTiling { workspace, layout } => {
                workspace_id(*workspace)?;
                if let Some(layout) = layout {
                    layout.validate()?;
                    for id in layout.members() {
                        placement_id(id)?;
                    }
                }
            }
            Mutation::SetEnvironment { workspace, value } => {
                workspace_id(*workspace)?;
                value.validate()?;
            }
            Mutation::SetDynamics { workspace, value } => {
                workspace_id(*workspace)?;
                if !value.rules.valid() {
                    return Err("Invalid workspace rule processing limits.".into());
                }
            }
            Mutation::SetTheme { workspace, value } => {
                workspace_id(*workspace)?;
                if value
                    .as_ref()
                    .is_some_and(|name| !super::super::style::valid_name(name))
                {
                    return Err("Invalid theme name.".into());
                }
            }
            Mutation::DefineTheme {
                workspace,
                name,
                theme,
            } => {
                workspace_id(*workspace)?;
                if !super::super::style::valid_name(name)
                    || theme.as_ref().is_some_and(|theme| !theme.valid())
                {
                    return Err("Invalid workspace theme.".into());
                }
            }
            Mutation::SetPaint {
                workspace,
                placement,
                token,
                binding,
            } => {
                workspace_id(*workspace)?;
                placement_id(placement)?;
                if !matches!(token.as_str(), "SandBackground" | "SandBorder")
                    || binding.as_ref().is_some_and(|paint| !paint.valid(token))
                {
                    return Err("Use a bounded color palette and a named paint input.".into());
                }
            }
            Mutation::SetToken {
                workspace,
                placement,
                theme,
                token,
                value,
            } => {
                workspace_id(*workspace)?;
                if let Some(id) = placement {
                    placement_id(id)?;
                }
                if (placement.is_some() && theme.is_some())
                    || theme
                        .as_ref()
                        .is_some_and(|name| !super::super::style::valid_name(name))
                    || !super::super::style::valid_name(token)
                    || value
                        .as_ref()
                        .is_some_and(|value| !super::super::style::valid_name(value))
                {
                    return Err("Choose one token and one scope.".into());
                }
            }
            Mutation::SetSetting {
                placement,
                key,
                value,
            } => {
                placement_id(placement)?;
                if key.is_empty()
                    || key.len() > 80
                    || !(value.is_string() || value.is_number() || value.is_boolean())
                {
                    return Err("Set one registered scalar component setting.".into());
                }
            }
            Mutation::Rebind { placement, records } => {
                placement_id(placement)?;
                if records.is_empty()
                    || records.len() > 32
                    || records
                        .iter()
                        .any(|(from, to)| !valid_uid(from, "r") || !valid_uid(to, "r"))
                {
                    return Err("Rebind 1–32 existing Record UIDs to resolved Record UIDs.".into());
                }
            }
            Mutation::Patch { placement, changes } => {
                placement_id(placement)?;
                if changes.is_empty() || changes.len() > 256 {
                    return Err("Apply 1–256 authored changes in a patch.".into());
                }
                for change in changes {
                    change.validate()?;
                }
            }
            Mutation::Duplicate {
                placement,
                copy,
                workspace,
                position,
            } => {
                placement_id(placement)?;
                placement_id(copy)?;
                workspace_id(*workspace)?;
                Geometry {
                    position: *position,
                    size: [1.0; 2],
                }
                .validate()?;
            }
            Mutation::Group { placements, group } => {
                if placements.is_empty()
                    || placements.len() > MAX_PLACEMENTS
                    || group.as_ref().is_some_and(|group| {
                        group.len() != 32 || !group.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                {
                    return Err("Group 1–256 placements with a 32-digit hexadecimal group identity, or null to ungroup.".into());
                }
                let mut ids = BTreeSet::new();
                for placement in placements {
                    placement_id(placement)?;
                    if !ids.insert(placement) {
                        return Err("Group members must be unique.".into());
                    }
                }
            }
            Mutation::Add {
                placement,
                geometry,
                workspace,
                ..
            }
            | Mutation::AddWithMetadata {
                placement,
                geometry,
                workspace,
                ..
            } => {
                placement_id(placement)?;
                geometry.validate()?;
                workspace_id(*workspace)?;
                if let Mutation::AddWithMetadata { metadata, .. } = mutation
                    && !metadata.validate()
                {
                    return Err("Invalid placement metadata.".into());
                }
            }
            Mutation::SetRoomMembers { members } => {
                if members.is_empty() || members.len() > MAX_PLACEMENTS {
                    return Err("Assign between one and 256 room members at a time.".into());
                }
                for (id, member) in members {
                    placement_id(id)?;
                    if member.as_ref().is_some_and(|member| !member.valid()) {
                        return Err("Invalid room membership.".into());
                    }
                }
            }
            Mutation::SetMetadata {
                placement,
                metadata,
            } => {
                placement_id(placement)?;
                if !metadata.validate() {
                    return Err("Invalid canvas placement metadata.".into());
                }
            }
            Mutation::Configure { placement, .. } | Mutation::Remove { placement } => {
                placement_id(placement)?
            }
            Mutation::Stack { placement, above } => {
                placement_id(placement)?;
                if let Some(anchor) = above {
                    placement_id(anchor)?;
                    if anchor == placement {
                        return Err("Choose a different stacking anchor.".into());
                    }
                }
            }
            Mutation::Move {
                placement,
                workspace,
                position,
            } => {
                placement_id(placement)?;
                workspace_id(*workspace)?;
                Geometry {
                    position: *position,
                    size: [1.0, 1.0],
                }
                .validate()?;
            }
            Mutation::Resize { placement, size } => {
                placement_id(placement)?;
                Geometry {
                    position: [0.0, 0.0],
                    size: *size,
                }
                .validate()?;
            }
            Mutation::CreateWorkspace { name } => workspace_name(name)?,
            Mutation::RenameWorkspace { workspace, name } => {
                workspace_id(*workspace)?;
                workspace_name(name)?;
            }
            Mutation::SwitchWorkspace { workspace } | Mutation::RemoveWorkspace { workspace } => {
                workspace_id(*workspace)?
            }
            Mutation::Undo { receipt } | Mutation::UndoChanges { receipt } => {
                request_identifier(receipt)?
            }
        }
        Ok(())
    }
}

impl Request {
    pub fn is_mutation(&self) -> bool {
        matches!(
            self,
            Self::Mutate { .. }
                | Self::Scene {
                    query: crate::canvas::scene::operation::Request::Submit { .. },
                    ..
                }
        )
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Scene { workspace, query } => {
                use crate::canvas::scene::operation::Request;
                workspace_id(*workspace)?;
                if crate::json::encoded_len(self).map_err(|e| e.to_string())? > 2048 {
                    return Err("Scene command exceeds 2 KiB.".into());
                }
                match query {
                    Request::Inspect => (),
                    Request::Submit { edit } => edit.validate()?,
                    Request::Receipt {
                        document,
                        request_id,
                    } => {
                        if !document.valid() {
                            return Err("Invalid scene document identity.".into());
                        }
                        request_identifier(request_id)?;
                    }
                }
            }
            Self::InspectElement {
                placement,
                offset,
                limit,
            } => {
                placement_id(placement)?;
                if *limit == 0 || *limit > 128 || *offset > 16_384 {
                    return Err("Inspect 1–128 parts at a bounded offset.".into());
                }
            }
            Self::Export { placement, name } => {
                placement_id(placement)?;
                workspace_name(name)?;
            }
            Self::Inspect { limit, offset, .. }
                if *limit == 0 || *limit > MAX_PLACEMENTS || *offset > 1_000_000 =>
            {
                return Err("Inspect 1–256 placements at a bounded offset.".into());
            }
            Self::Mutate {
                request_id,
                mutation,
                ..
            } => {
                request_identifier(request_id)?;
                mutation.validate_operations()?;
            }
            Self::Receipt { request_id } => request_identifier(request_id)?,
            _ => {}
        }
        bounded(self)
    }
}
