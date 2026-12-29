#[allow(dead_code)]
mod exact;
mod order;

use darner_loader::replace::ReplaceError;

pub(super) fn install() -> Result<(), ReplaceError> {
    order::install()
}
