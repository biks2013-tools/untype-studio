//! `UserDefaults` as the Swift app uses it: the standard domain of the
//! running app (its bundle identifier, `com.giorgosmarinos.untype-studio`
//! when packaged; the executable's name for a bare binary) or a named suite.
//!
//! The Swift app keeps UI state there (the selected Settings pane under
//! `studio.settings.selectedPane`, appearance, window state); real settings
//! are in the shared `.env` file (see `shared_settings_store`).
//!
//! ```ignore
//! let defaults = UserDefaults::standard();
//! let pane = defaults.string("studio.settings.selectedPane");   // .string(forKey:)
//! defaults.set_string("studio.settings.selectedPane", "asking"); // .set(_:forKey:)
//! let other = UserDefaults::suite("com.giorgosmarinos.ntakker");  // UserDefaults(suiteName:)
//! ```

use objc2::AnyThread;
use objc2::rc::Retained;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use objc2_foundation::{NSNumber, NSString, NSUserDefaults};

/// A `UserDefaults` instance: Foundation's, or a store in memory that
/// answers like it (tests and harnesses, so that nothing is written to
/// `~/Library/Preferences`; see [`UserDefaults::in_memory`]).
#[derive(Clone)]
pub struct UserDefaults {
    inner: Inner,
}

#[derive(Clone)]
enum Inner {
    Foundation(Retained<NSUserDefaults>),
    Memory(Arc<Mutex<BTreeMap<String, Stored>>>),
}

/// A value kept by the in-memory store, as the setter received it.
#[derive(Clone, Debug, PartialEq)]
enum Stored {
    String(String),
    Bool(bool),
    Double(f64),
    Integer(i64),
}

impl Stored {
    /// The number `UserDefaults` would hold for this value (`None` for a string).
    fn number(&self) -> Option<Retained<NSNumber>> {
        match self {
            Stored::String(_) => None,
            Stored::Bool(value) => Some(NSNumber::new_bool(*value)),
            Stored::Double(value) => Some(NSNumber::new_f64(*value)),
            Stored::Integer(value) => Some(NSNumber::new_isize(*value as isize)),
        }
    }
}

impl UserDefaults {
    /// `UserDefaults.standard`.
    pub fn standard() -> Self {
        UserDefaults { inner: Inner::Foundation(NSUserDefaults::standardUserDefaults()) }
    }

    /// `UserDefaults(suiteName: name)`: another app's preferences. `None`
    /// where Foundation returns `nil` (the name is the app's own bundle
    /// identifier or the global domain).
    pub fn suite(name: &str) -> Option<Self> {
        let inner = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&NSString::from_str(name)))?;
        Some(UserDefaults { inner: Inner::Foundation(inner) })
    }

    /// A store that lives in memory only, shared by its clones. A value
    /// read back under another type is converted as `UserDefaults` was
    /// seen to convert it on macOS 27 (a probe over a named suite,
    /// 2026-12-27): a number through `NSNumber` (`stringValue`,
    /// `boolValue`, `doubleValue`, `integerValue`); a string as a double
    /// through `NSString.doubleValue`, as a Bool by
    /// [`Self::string_as_bool`] and as an Int by
    /// [`Self::string_as_integer`], which are stricter than `NSString`'s
    /// own `boolValue` / `integerValue`. For tests and harnesses: a
    /// named suite always leaves a file in `~/Library/Preferences`
    /// (`cfprefsd` writes an empty one back after the domain is removed).
    pub fn in_memory() -> Self {
        UserDefaults { inner: Inner::Memory(Arc::new(Mutex::new(BTreeMap::new()))) }
    }

    /// `bool(forKey:)` of a stored string: `true` for "1" and, in any
    /// case, "true" and "yes"; `false` for everything else ("2", "y",
    /// " 1", "1.0" and "yes " included).
    fn string_as_bool(value: &str) -> bool {
        value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
    }

    /// `integer(forKey:)` of a stored string: the integer when the whole
    /// string is one — white space allowed before it, a sign allowed,
    /// nothing after it ("1 ", "1.0", "390.7" and "1e3" give 0). A value
    /// outside `Int` gives 0 here; Foundation's answer for it was not probed.
    fn string_as_integer(value: &str) -> i64 {
        let trimmed = value.trim_start_matches(|c: char| c == ' ' || c == '\t' || c == '\n' || c == '\r');
        let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return 0;
        }
        trimmed.strip_prefix('+').unwrap_or(trimmed).parse::<i64>().unwrap_or(0)
    }

    fn stored(values: &Mutex<BTreeMap<String, Stored>>, key: &str) -> Option<Stored> {
        values.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(key).cloned()
    }

    fn store(values: &Mutex<BTreeMap<String, Stored>>, key: &str, value: Stored) {
        values.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(key.to_string(), value);
    }

    /// `object(forKey:) != nil`.
    pub fn has(&self, key: &str) -> bool {
        match &self.inner {
            Inner::Foundation(inner) => inner.objectForKey(&NSString::from_str(key)).is_some(),
            Inner::Memory(values) => Self::stored(values, key).is_some(),
        }
    }

    /// `string(forKey:)`: the string, a number as its text, or `None`.
    pub fn string(&self, key: &str) -> Option<String> {
        match &self.inner {
            Inner::Foundation(inner) => inner.stringForKey(&NSString::from_str(key)).map(|s| s.to_string()),
            Inner::Memory(values) => match Self::stored(values, key)? {
                Stored::String(value) => Some(value),
                number => number.number().map(|n| n.stringValue().to_string()),
            },
        }
    }

    /// `bool(forKey:)`: `false` when unset.
    pub fn bool(&self, key: &str) -> bool {
        match &self.inner {
            Inner::Foundation(inner) => inner.boolForKey(&NSString::from_str(key)),
            Inner::Memory(values) => match Self::stored(values, key) {
                None => false,
                Some(Stored::String(value)) => Self::string_as_bool(&value),
                Some(number) => number.number().is_some_and(|n| n.boolValue()),
            },
        }
    }

    /// `double(forKey:)`: `0` when unset.
    pub fn double(&self, key: &str) -> f64 {
        match &self.inner {
            Inner::Foundation(inner) => inner.doubleForKey(&NSString::from_str(key)),
            Inner::Memory(values) => match Self::stored(values, key) {
                None => 0.0,
                Some(Stored::String(value)) => NSString::from_str(&value).doubleValue(),
                Some(number) => number.number().map_or(0.0, |n| n.doubleValue()),
            },
        }
    }

    /// `integer(forKey:)`: `0` when unset.
    pub fn integer(&self, key: &str) -> i64 {
        match &self.inner {
            Inner::Foundation(inner) => inner.integerForKey(&NSString::from_str(key)) as i64,
            Inner::Memory(values) => match Self::stored(values, key) {
                None => 0,
                Some(Stored::String(value)) => Self::string_as_integer(&value),
                Some(number) => number.number().map_or(0, |n| n.integerValue() as i64),
            },
        }
    }

    /// `set(_ value: String, forKey:)`.
    pub fn set_string(&self, key: &str, value: &str) {
        match &self.inner {
            Inner::Foundation(inner) => {
                let value = NSString::from_str(value);
                // SAFETY: an NSString is a property-list object.
                unsafe { inner.setObject_forKey(Some(&value), &NSString::from_str(key)) };
            }
            Inner::Memory(values) => Self::store(values, key, Stored::String(value.to_string())),
        }
    }

    /// `set(_ value: Bool, forKey:)`.
    pub fn set_bool(&self, key: &str, value: bool) {
        match &self.inner {
            Inner::Foundation(inner) => inner.setBool_forKey(value, &NSString::from_str(key)),
            Inner::Memory(values) => Self::store(values, key, Stored::Bool(value)),
        }
    }

    /// `set(_ value: Double, forKey:)`.
    pub fn set_double(&self, key: &str, value: f64) {
        match &self.inner {
            Inner::Foundation(inner) => inner.setDouble_forKey(value, &NSString::from_str(key)),
            Inner::Memory(values) => Self::store(values, key, Stored::Double(value)),
        }
    }

    /// `set(_ value: Int, forKey:)`.
    pub fn set_integer(&self, key: &str, value: i64) {
        match &self.inner {
            Inner::Foundation(inner) => inner.setInteger_forKey(value as isize, &NSString::from_str(key)),
            Inner::Memory(values) => Self::store(values, key, Stored::Integer(value)),
        }
    }

    /// `removeObject(forKey:)`.
    pub fn remove(&self, key: &str) {
        match &self.inner {
            Inner::Foundation(inner) => inner.removeObjectForKey(&NSString::from_str(key)),
            Inner::Memory(values) => {
                values.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(key);
            }
        }
    }

    /// `removePersistentDomain(forName:)`: deletes a suite. On an in-memory
    /// store it empties the store, whatever the name.
    pub fn remove_persistent_domain(&self, name: &str) {
        match &self.inner {
            Inner::Foundation(inner) => inner.removePersistentDomainForName(&NSString::from_str(name)),
            Inner::Memory(values) => values.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clear(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (On the in-memory store: a named suite always leaves a file in
    /// `~/Library/Preferences`.)
    #[test]
    fn strings_bools_and_doubles_round_trip() {
        let defaults = UserDefaults::in_memory();
        assert_eq!(defaults.string("pane"), None);
        assert!(!defaults.has("pane"));
        assert!(!defaults.bool("flag"));
        assert_eq!(defaults.double("ratio"), 0.0);
        assert_eq!(defaults.integer("count"), 0);

        defaults.set_string("pane", "asking");
        defaults.set_bool("flag", true);
        defaults.set_double("ratio", 0.35);
        defaults.set_integer("count", 7);
        assert_eq!(defaults.string("pane").as_deref(), Some("asking"));
        assert!(defaults.has("pane"));
        assert!(defaults.bool("flag"));
        assert_eq!(defaults.double("ratio"), 0.35);
        assert_eq!(defaults.integer("count"), 7);
        // `string(forKey:)` gives a number as text, as in Swift.
        assert_eq!(defaults.string("count").as_deref(), Some("7"));

        defaults.remove("pane");
        assert_eq!(defaults.string("pane"), None);
        defaults.remove_persistent_domain("any");
        assert!(!defaults.has("count"));
    }

    /// The expectations are `UserDefaults`' own answers on a named suite
    /// (probe of 2026-12-27, macOS 27).
    #[test]
    fn a_value_read_under_another_type_is_what_foundation_gives() {
        let defaults = UserDefaults::in_memory();
        // (string, bool, double, integer)
        let strings: [(&str, bool, f64, i64); 24] = [
            ("1", true, 1.0, 1),
            ("0", false, 0.0, 0),
            ("2", false, 2.0, 2),
            ("390", false, 390.0, 390),
            ("true", true, 0.0, 0),
            ("TRUE", true, 0.0, 0),
            ("t", false, 0.0, 0),
            ("Y", false, 0.0, 0),
            ("Yes", true, 0.0, 0),
            ("YES", true, 0.0, 0),
            ("no", false, 0.0, 0),
            (" 1", false, 1.0, 1),
            ("1 ", false, 1.0, 0),
            ("1.0", false, 1.0, 0),
            ("-1", false, -1.0, -1),
            ("01", false, 1.0, 1),
            ("yes ", false, 0.0, 0),
            ("", false, 0.0, 0),
            ("3.5abc", false, 3.5, 0),
            (" 12", false, 12.0, 12),
            ("390.7", false, 390.7, 0),
            ("1e3", false, 1000.0, 0),
            ("Cut", false, 0.0, 0),
            ("+5", false, 5.0, 5),
        ];
        for (text, as_bool, as_double, as_integer) in strings {
            defaults.set_string("k", text);
            assert_eq!(defaults.bool("k"), as_bool, "bool of {text:?}");
            assert_eq!(defaults.double("k"), as_double, "double of {text:?}");
            assert_eq!(defaults.integer("k"), as_integer, "integer of {text:?}");
            assert_eq!(defaults.string("k").as_deref(), Some(text));
        }
        // (double, bool, integer, string)
        for (value, as_bool, as_integer, as_string) in
            [(0.0, false, 0, "0"), (0.4, true, 0, "0.4"), (-2.5, true, -2, "-2.5"), (390.5, true, 390, "390.5"), (1e20, true, i64::MAX, "1e+20")]
        {
            defaults.set_double("k", value);
            assert_eq!(defaults.bool("k"), as_bool, "bool of {value}");
            assert_eq!(defaults.integer("k"), as_integer, "integer of {value}");
            assert_eq!(defaults.string("k").as_deref(), Some(as_string));
        }
        defaults.set_bool("k", true);
        assert_eq!((defaults.string("k").as_deref(), defaults.double("k"), defaults.integer("k")), (Some("1"), 1.0, 1));
        defaults.set_bool("k", false);
        assert_eq!((defaults.string("k").as_deref(), defaults.integer("k")), (Some("0"), 0));
        defaults.set_integer("k", 7);
        assert_eq!((defaults.string("k").as_deref(), defaults.bool("k"), defaults.double("k")), (Some("7"), true, 7.0));
    }

    #[test]
    fn a_clone_sees_the_values() {
        let defaults = UserDefaults::in_memory();
        defaults.set_string("k", "v");
        let again = defaults.clone();
        assert_eq!(again.string("k").as_deref(), Some("v"));
    }
}
