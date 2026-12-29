mod heap;
mod pending;
mod tracks;

use darner_loader::replace::ReplaceError;

pub(super) fn install() -> Result<(), ReplaceError> {
    heap::install()?;
    tracks::install()?;
    pending::install()
}
