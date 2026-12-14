//! Arc's Profiles (Cra's ProfileNames, SpaceProfiles and its Profiles pane): sign-ins, cookies and
//! site storage kept apart. Every space is on Default until it is moved onto another profile, and
//! spaces on the same profile share their sign-ins. Default can be renamed but never deleted, and a
//! profile is deleted only while no space uses it, as in Arc.

use crate::codec::Id;
use crate::sidebar::{BrowserProfile, SidebarDocument, Space};

/// The default profile's name until it is renamed.
pub const DEFAULT_NAME: &str = "Default";

/// A typed name as it is kept: trimmed, None when nothing is left.
pub fn cleaned(typed: &str) -> Option<String> {
    let name = typed.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// New Space preselects the profile of the space it was opened from; one that is gone is Default.
pub fn for_new_space(focused: Option<&Space>, profiles: &[BrowserProfile]) -> Option<Id> {
    focused.and_then(|s| s.profile_id).filter(|id| profiles.iter().any(|p| p.id == *id))
}

impl SidebarDocument {
    pub fn profile_list(&self) -> &[BrowserProfile] {
        self.profiles.as_deref().unwrap_or(&[])
    }

    /// The name shown for profile `id` (None: Default).
    pub fn profile_name(&self, id: Option<Id>) -> String {
        match id {
            None => self.default_profile_name.as_deref().and_then(cleaned).unwrap_or_else(|| DEFAULT_NAME.into()),
            Some(id) => self.profile_list().iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_else(|| DEFAULT_NAME.into()),
        }
    }

    /// The profile space `space`'s pages load in: None for Default, or for a profile that is gone.
    pub fn profile_of_space(&self, space: Id) -> Option<Id> {
        let id = self.spaces.iter().find(|s| s.id == space)?.profile_id?;
        self.profile_list().iter().any(|p| p.id == id).then_some(id)
    }

    /// How many spaces use profile `id`.
    pub fn spaces_using(&self, id: Option<Id>) -> usize {
        self.spaces.iter().filter(|s| self.profile_of_space(s.id) == id).count()
    }

    /// A new profile, after the others. None when the name is empty.
    pub fn create_profile(&mut self, typed: &str) -> Option<Id> {
        let name = cleaned(typed)?;
        let id = Id::new();
        self.profiles.get_or_insert_with(Vec::new).push(BrowserProfile { id, name });
        Some(id)
    }

    /// Renames a profile, Default too; an empty name does nothing.
    pub fn rename_profile(&mut self, id: Option<Id>, typed: &str) -> bool {
        let Some(name) = cleaned(typed) else { return false };
        match id {
            None => {
                self.default_profile_name = (name != DEFAULT_NAME).then_some(name);
                true
            }
            Some(id) => match self.profiles.as_mut().and_then(|l| l.iter_mut().find(|p| p.id == id)) {
                Some(p) => {
                    p.name = name;
                    true
                }
                None => false,
            },
        }
    }

    /// Deletes a profile no space uses. Default can't be deleted.
    pub fn delete_profile(&mut self, id: Id) -> bool {
        if self.spaces_using(Some(id)) > 0 {
            return false;
        }
        let Some(list) = self.profiles.as_mut() else { return false };
        let before = list.len();
        list.retain(|p| p.id != id);
        let gone = list.len() != before;
        if list.is_empty() {
            self.profiles = None;
        }
        if let Some(favs) = self.profile_favorites.as_mut() {
            favs.retain(|f| f.profile_id != Some(id));
        }
        gone
    }

    /// Moves space `space` onto profile `profile` (None: Default). False when nothing changed.
    pub fn set_space_profile(&mut self, space: Id, profile: Option<Id>) -> bool {
        let profile = profile.filter(|id| self.profile_list().iter().any(|p| p.id == *id));
        let Some(s) = self.spaces.iter_mut().find(|s| s.id == space) else { return false };
        if s.profile_id == profile {
            return false;
        }
        s.profile_id = profile;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_default() {
        let mut d = SidebarDocument::fresh();
        assert_eq!(d.profile_name(None), "Default");
        assert!(d.rename_profile(None, "  Kari "));
        assert_eq!(d.profile_name(None), "Kari");
        assert!(!d.rename_profile(None, "   "), "an empty name does nothing");
        assert!(d.rename_profile(None, "Default"));
        assert_eq!(d.default_profile_name, None, "back to its own name, nothing kept");
        assert_eq!(d.create_profile(" "), None);
        let work = d.create_profile("Work").unwrap();
        assert_eq!(d.profile_name(Some(work)), "Work");
        assert!(d.rename_profile(Some(work), "Jobb"));
        assert_eq!(d.profile_name(Some(work)), "Jobb");
    }

    #[test]
    fn spaces_move_between_profiles_and_a_used_one_stays() {
        let mut d = SidebarDocument::fresh();
        let space = d.spaces[0].id;
        let work = d.create_profile("Work").unwrap();
        assert_eq!(d.spaces_using(None), 1);
        assert!(d.set_space_profile(space, Some(work)));
        assert!(!d.set_space_profile(space, Some(work)), "already there");
        assert_eq!(d.profile_of_space(space), Some(work));
        assert_eq!(d.spaces_using(Some(work)), 1);
        assert_eq!(d.spaces_using(None), 0);
        assert!(!d.delete_profile(work), "a space uses it");
        assert!(d.set_space_profile(space, None));
        assert!(d.delete_profile(work));
        assert_eq!(d.profiles, None);
        assert!(!d.set_space_profile(space, Some(work)) && d.profile_of_space(space).is_none(), "a profile that is gone is Default");
    }

    #[test]
    fn a_new_space_takes_the_focused_spaces_profile() {
        let mut d = SidebarDocument::fresh();
        let work = d.create_profile("Work").unwrap();
        let space = d.spaces[0].id;
        assert_eq!(for_new_space(d.spaces.first(), d.profile_list()), None);
        d.set_space_profile(space, Some(work));
        assert_eq!(for_new_space(d.spaces.first(), d.profile_list()), Some(work));
        assert_eq!(for_new_space(None, d.profile_list()), None);
    }
}
