use super::Engine;
use crate::catalogue::ModelInfo;
use crate::{Error, ErrorCode, Result};
use std::path::Path;
use std::sync::Arc;

pub(super) fn load_phonon(_info: &'static ModelInfo, _dir: &Path) -> Result<Arc<dyn Engine>> {
    Err(Error::new(ErrorCode::Internal, "not built yet"))
}

pub(super) fn load_pocket(_info: &'static ModelInfo, _dir: &Path) -> Result<Arc<dyn Engine>> {
    Err(Error::new(ErrorCode::Internal, "not built yet"))
}
