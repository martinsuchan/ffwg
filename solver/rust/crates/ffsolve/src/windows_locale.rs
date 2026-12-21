//! Port of `WindowsLocale.cs`: the two Windows regional settings that decide
//! how a CSV opens in Excel, the list separator and the decimal separator
//! (Region > Additional settings).
//!
//! Read from the OS, as C# does (it builds with `InvariantGlobalization`, so
//! .NET's culture would always answer "," and "."). These are also user
//! *overrides*, not just the locale default: someone on a Czech machine who has
//! set the separator to a comma gets a comma.

/// The Windows locale settings ff1-results.csv follows.
pub struct WindowsLocale;

impl WindowsLocale {
    #[cfg(windows)]
    const LOCALE_SLIST: u32 = 0x0000_000C;

    #[cfg(windows)]
    const LOCALE_SDECIMAL: u32 = 0x0000_000E;

    /// The Windows list separator (";" in cs/de/fr, "," in en), "," if unknown
    /// (and everywhere off Windows, as C# under `InvariantGlobalization`).
    pub fn list_separator() -> String {
        #[cfg(windows)]
        {
            Self::query(Self::LOCALE_SLIST, ",")
        }
        #[cfg(not(windows))]
        {
            ",".to_string()
        }
    }

    /// The Windows decimal separator ("," in cs/de/fr, "." in en), "." if
    /// unknown (and everywhere off Windows).
    pub fn decimal_separator() -> String {
        #[cfg(windows)]
        {
            Self::query(Self::LOCALE_SDECIMAL, ".")
        }
        #[cfg(not(windows))]
        {
            ".".to_string()
        }
    }

    /// Reads one LOCALE_* string for the user's default locale.
    #[cfg(windows)]
    fn query(what: u32, fallback: &str) -> String {
        use windows_sys::Win32::Globalization::GetLocaleInfoEx;

        let mut buffer = [0u16; 16];
        // SAFETY: a null locale name is LOCALE_NAME_USER_DEFAULT; the buffer
        // and its length in UTF-16 units are valid for the call.
        let written = unsafe { GetLocaleInfoEx(std::ptr::null(), what, buffer.as_mut_ptr(), buffer.len() as i32) };

        // The count includes the terminating null.
        if written > 1 { String::from_utf16_lossy(&buffer[..written as usize - 1]) } else { fallback.to_string() }
    }
}
