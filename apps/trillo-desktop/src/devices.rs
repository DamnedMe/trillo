//! The devices of the account and the link of a phone, as the window shows
//! them: the QR code as a picture, the list as rows, the time left as text.

use chrono::{Datelike, Local, TimeZone};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use trillo_protocol::api::DeviceInfo;

use crate::DeviceRow;

/// Light modules around the code, on each side: readers want four.
const QUIET: usize = 4;

/// The QR code of an address, one pixel per module, and how many modules it
/// has on a side with its light border. `None` if the address does not fit
/// in a code (it always does: it is some 120 characters).
pub fn qr(address: &str) -> Option<(Image, i32)> {
    // The middle level of error correction: a screen is a clean thing to
    // read, and a smaller code is read from further away.
    let code =
        qrcode::QrCode::with_error_correction_level(address.as_bytes(), qrcode::EcLevel::M).ok()?;
    let modules = code.width();
    let side = modules + 2 * QUIET;
    let dark = code.to_colors();
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(side as u32, side as u32);
    for (i, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i % side, i / side);
        let inside = (QUIET..QUIET + modules).contains(&x) && (QUIET..QUIET + modules).contains(&y);
        let on = inside && dark[(y - QUIET) * modules + (x - QUIET)] == qrcode::Color::Dark;
        *pixel = if on {
            Rgba8Pixel::new(0x18, 0x18, 0x1B, 0xFF)
        } else {
            Rgba8Pixel::new(0xFF, 0xFF, 0xFF, 0xFF)
        };
    }
    Some((Image::from_rgba8(pixels), side as i32))
}

/// The time left before `expires_at`, as `4:32`; empty once it is over.
pub fn time_left(expires_at: i64, now: i64) -> String {
    let seconds = (expires_at - now) / 1000;
    if seconds <= 0 {
        return String::new();
    }
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

const MONTHS: [&str; 12] = [
    "gennaio",
    "febbraio",
    "marzo",
    "aprile",
    "maggio",
    "giugno",
    "luglio",
    "agosto",
    "settembre",
    "ottobre",
    "novembre",
    "dicembre",
];

/// "l'11 dicembre 2026", "il 3 marzo 2026".
fn on_date(ms: i64) -> String {
    let Some(day) = Local.timestamp_millis_opt(ms).single() else {
        return String::new();
    };
    let article = if matches!(day.day(), 1 | 8 | 11) {
        "l'"
    } else {
        "il "
    };
    format!(
        "{article}{} {} {}",
        day.day(),
        MONTHS[day.month0() as usize],
        day.year()
    )
}

/// Whether a device is a phone, from the name it gave itself.
fn is_phone(name: &str) -> bool {
    let name = name.to_lowercase();
    ["iphone", "ipad", "android", "telefono", "browser"]
        .iter()
        .any(|word| name.contains(word))
}

/// The rows of the list: this computer first, then the others, oldest first.
pub fn rows(mut devices: Vec<DeviceInfo>) -> Vec<DeviceRow> {
    devices.sort_by_key(|d| (!d.current, d.created_at));
    devices
        .into_iter()
        .map(|d| {
            let since = format!("collegato {}", on_date(d.created_at));
            DeviceRow {
                detail: if d.current {
                    format!("{} · {since}", d.name)
                } else {
                    capital(&since)
                }
                .into(),
                phone: is_phone(&d.name),
                current: d.current,
                name: d.name.into(),
                id: d.device_id.into(),
            }
        })
        .collect()
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// What went over to the phone, in words.
pub fn summary(chats: u32, messages: u32) -> String {
    if messages == 0 {
        return String::new();
    }
    let chats = match chats {
        1 => "1 chat".to_string(),
        n => format!("{n} chat"),
    };
    let messages = match messages {
        1 => "1 messaggio".to_string(),
        n => format!("{n} messaggi"),
    };
    format!("Gli ho passato {chats} con {messages}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_of_a_link_address_has_a_light_border() {
        let address = format!(
            "https://trillo.example.workers.dev/#collega=l_{}.{}",
            "a".repeat(24),
            "B".repeat(43)
        );
        let (image, side) = qr(&address).expect("the address fits");
        assert_eq!(image.size().width as i32, side);
        assert_eq!(image.size().height as i32, side);
        // Versions 1 to 40 have 21 to 177 modules; with the border, 8 more.
        assert!((29..=185).contains(&side), "{side}");
        // Few enough modules for four pixels each in the 272 it is given.
        assert!(side <= 68, "{side}");
        let pixels = image.to_rgba8().expect("pixels");
        let px = pixels.as_slice();
        let light = |x: usize, y: usize| px[y * side as usize + x].r == 0xFF;
        assert!((0..side as usize).all(|i| light(i, 0) && light(0, i) && light(i, 3)));
        // The finder pattern's corner, just inside the border.
        assert!(!light(QUIET, QUIET));
    }

    #[test]
    fn the_time_left_counts_down_to_nothing() {
        assert_eq!(time_left(272_000, 0), "4:32");
        assert_eq!(time_left(9_999, 0), "0:09");
        assert_eq!(time_left(1_000, 5_000), "");
    }

    #[test]
    fn this_computer_comes_first_in_the_list() {
        let device = |id: &str, name: &str, at: i64, current: bool| DeviceInfo {
            device_id: id.into(),
            name: name.into(),
            created_at: at,
            last_seen: None,
            current,
        };
        let list = rows(vec![
            device("d2", "iPhone", 2_000, false),
            device("d1", "PC ufficio", 5_000, true),
        ]);
        assert_eq!(list[0].id, "d1");
        assert!(list[0].current && !list[0].phone);
        assert!(list[0].detail.starts_with("PC ufficio · collegato "));
        assert!(list[1].phone);
        assert!(list[1].detail.starts_with("Collegato "));
    }

    #[test]
    fn what_went_over_is_said_in_words() {
        assert_eq!(summary(0, 0), "");
        assert_eq!(summary(1, 1), "Gli ho passato 1 chat con 1 messaggio.");
        assert_eq!(summary(3, 120), "Gli ho passato 3 chat con 120 messaggi.");
    }
}
