//! Which copy this is: the packager says so while it builds, and the answer changes a few
//! things — where updates come from, and what the app may reach outside its own folder.

/// The copy Partner Center packs, which arrives without the broad file access capability.
const STORE: bool = option_env!("RUBI_STORE_BUILD").is_some();

/// Whether this is the copy that goes to the Store.
pub fn store() -> bool {
    STORE
}

/// Where this copy is updated from, as the settings page names it.
pub fn channel() -> &'static str {
    if STORE {
        "微软商店"
    } else {
        "GitHub"
    }
}
