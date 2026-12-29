mod boxes;
mod conditions;
mod groups;
mod lots;
mod marks;
mod models;
mod pose;
mod view;

pub(super) use marks::listed;

use darner_loader::replace::ReplaceError;

pub(super) fn install(fast_simulation: bool) -> Result<(), ReplaceError> {
    pose::install()?;
    marks::install(fast_simulation)?;
    boxes::install()?;
    models::install();
    lots::install();
    conditions::install();
    groups::install()
}
