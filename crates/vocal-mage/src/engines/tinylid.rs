use super::Engine;
use crate::{Error, ErrorCode, Result};
use std::path::Path;
use std::sync::Arc;

pub(super) fn load(_dir: &Path) -> Result<Arc<dyn Engine>> {
    Err(Error::new(ErrorCode::Internal, "not built yet"))
}
