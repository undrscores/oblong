//! A month, under the clock.

use jiff::civil::{Date, Weekday};
use jiff::ToSpan;

use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};

/// Weeks are drawn as six lines, whatever month it is: the panel does not change its size.
const WEEKS: usize = 6;

fn cell(c: &Config) -> (f32, f32) {
    ((c.font_size * 2.6).round(), (c.font_size * 2.0).round())
}

fn columns(c: &Config) -> usize {
    7 + usize::from(c.calendar.week_numbers)
}

pub fn size(c: &Config) -> (u32, u32) {
    let ((w, h), edge) = (cell(c), 2.0 * (c.border.ceil() + (c.padding / 2.0).round()));
    ((columns(c) as f32 * w + edge) as u32, ((WEEKS + 2) as f32 * h + edge) as u32)
}

/// The day at the left of the first line: the first of the month, or one before it.
fn begin(month: Date, first: Weekday) -> Date {
    let first_day = month.first_of_month();
    first_day.checked_sub(i64::from(first_day.weekday().since(first)).days()).unwrap_or(first_day)
}

pub fn go(month: Date, by: i32) -> Date {
    month.first_of_month().checked_add(by.months()).unwrap_or(month)
}

/// The names of the days are those of the clock's language: as jiff has them, in English.
pub fn draw(p: &mut Paper, month: Date, today: Date, c: &Config, uwc: Rgba, size: Rect) {
    let color = |n| c.colors.get(n, uwc);
    p.fill(size, color(Color::Background));
    p.outline(size, c.border, color(Color::Line));
    let ((w, h), edge) = (cell(c), c.border.ceil() + (c.padding / 2.0).round());
    let numbers = usize::from(c.calendar.week_numbers);
    let place = |x: usize, y: usize| Rect::new(edge + x as f32 * w, edge + y as f32 * h, w, h);
    let middle = |p: &mut Paper, text: &str, r: Rect, of: Rgba| {
        let wide = p.width(text, c.font_size);
        p.text(text, Rect { x: (r.x + (r.w - wide) / 2.0).round(), w: wide + 1.0, ..r }, c.font_size, of);
    };
    let title = Rect { w: size.w - 2.0 * edge, ..place(0, 0) };
    middle(p, &month.strftime("%B %Y").to_string(), title, color(Color::Text));
    let first = c.calendar.first_day;
    for (i, day) in first.cycle_forward().take(7).enumerate() {
        // (Any day of that name.)
        let name = begin(month, day).strftime("%a").to_string();
        middle(p, &name.chars().take(2).collect::<String>(), place(i + numbers, 1), color(Color::Dim));
    }
    let start = begin(month, first);
    for i in 0..WEEKS * 7 {
        let Ok(day) = start.checked_add((i as i64).days()) else { continue };
        let r = place(i % 7 + numbers, i / 7 + 2);
        if numbers > 0 && i % 7 == 0 {
            // The number is that of the week's Thursday.
            let thursday = first.cycle_forward().position(|d| d == Weekday::Thursday).unwrap_or(0) as i64;
            let week = day.checked_add(thursday.days()).unwrap_or(day).iso_week_date().week();
            middle(p, &week.to_string(), place(0, i / 7 + 2), color(Color::Dim));
        }
        if day == today {
            p.fill(r, color(Color::Accent));
        }
        let look = match day.month() == month.month() {
            _ if day == today => c.colors.on(Color::Accent, uwc),
            true => color(Color::Text),
            false => color(Color::Dim),
        };
        middle(p, &day.day().to_string(), r, look);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn a_month_begins_in_its_first_week() {
        let march = date(2027, 3, 17); // the first is a Monday
        assert_eq!(begin(march, Weekday::Monday), date(2027, 3, 1));
        assert_eq!(begin(march, Weekday::Sunday), date(2027, 2, 28));
        assert_eq!(begin(go(march, -1), Weekday::Monday), date(2027, 2, 1));
        assert_eq!((go(march, 10), go(date(2027, 1, 31), 1)), (date(2028, 1, 1), date(2027, 2, 1)));
        // The longest that a month can be on paper fits.
        let may = begin(date(2027, 5, 1), Weekday::Monday);
        assert!(may.checked_add(41.days()).unwrap() >= date(2027, 5, 31));
    }
}
