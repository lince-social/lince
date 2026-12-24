use crate::{Protein, ProteinError};
use protein_authority::query::{self, ValidationError};
use store::sqlx::Error::Protocol;

pub(crate) fn protocol(error: ValidationError) -> ProteinError {
    Protocol(error.into_reason())
}

pub fn validate(protein: &Protein) -> Result<(), ProteinError> {
    query::validate(protein).map_err(protocol)
}
