use kael_shared::domain::kbd::cap;
use super::{cell, clean, detail_view::title, fit, McpPicker, Part};
use crate::render::look::{dashed, key_rows, marker, menu_top, Look, Role};
use crate::render::{display_width, truncate_to_width, wrap_to_width, Style};
use kael_backend::infrastructure::mcp_list::{Held, Listed, Place};

impl McpPicker {
    /// The question: which files it goes from, each with a tick, and what goes with it.
    pub(super) fn render_delete(&self, at: usize, width: usize, most: usize, style: Style) -> Vec<String> {
        let lk = Look::new(style);
        let Some(first) = self.doomed.first() else { return Vec::new() };
        let first_server = first.server;
        let places: Vec<Place> = self.doomed.iter().map(|doomed| self.list[doomed.server].place).collect();
        let several = places.iter().any(|place| *place != places[0]);
        let right = if several { "in more than one place" } else { title(places[0]) };
        let question = format!("delete {}?", clean(&self.list[first.server].name));
        let mut top = menu_top(&question, right, width, &lk);
        let target = std::iter::once(String::new()).chain(wrap_to_width(&clean(self.list[first.server].target()), width).iter().map(|line| lk.secondary(line))).collect();
        let of = |doomed: &super::Doomed| self.list[doomed.server].by(doomed.provider);
        let end_of = |doomed: &super::Doomed| if doomed.spared { "stays in" } else { "goes from" };
        let row = |(row, doomed): (usize, &super::Doomed)| {
            let (here, held) = (row == at, of(doomed));
            let role = if here { Role::Ink } else { Role::Secondary };
            let tick = if doomed.spared { lk.faint("○") } else { lk.alert("✗") };
            let mut file = held.map(|held| self.file(held)).unwrap_or_default();
            if several {
                file = format!("{file}, for {}", title(self.list[doomed.server].place));
            }
            let name = format!("{}{tick} {}  {}", lk.paint(role, marker(here)), lk.paint(role, &cell(doomed.provider.name(), self.provider_width())), lk.faint(end_of(doomed)));
            let one_line = format!("{name} {}", lk.faint(&file));
            let other = held.filter(|held| held.target != self.list[first_server].target()).map(|held| self.under(&held.target, Role::Secondary, width, &lk));
            let whole = if display_width(&one_line) <= width { vec![one_line.clone()] } else { std::iter::once(name).chain(self.under(&file, Role::Faint, width, &lk)).collect() };
            (truncate_to_width(&one_line, width), whole.into_iter().chain(other.unwrap_or_default()).collect::<Vec<_>>())
        };
        let said = self.what_goes(width, &lk);
        let gone = self.doomed.iter().filter(|doomed| !doomed.spared).count();
        let yes = if gone > 1 { format!("delete from {gone}") } else { "delete".into() };
        let mut pairs = vec![("y", yes.as_str()), (cap::SPACE, "leave one out"), ("n", "keep it")];
        if self.doomed.len() < 2 {
            pairs.remove(1);
        }
        if gone == 0 {
            pairs.remove(0);
        }
        let end = key_rows(&pairs, width, &lk);
        let rule = vec![dashed(width, &lk)];
        let (short, whole): (Vec<String>, Vec<Vec<String>>) = self.doomed.iter().enumerate().map(row).unzip();
        let room = most.saturating_sub(1 + end.len());
        let mut rows: Vec<String> = std::iter::once(String::new()).chain(whole.into_iter().flatten()).collect();
        if rows.len() > room {
            rows = short;
        }
        if rows.len() > room {
            let seen = room.max(1);
            let from = (at + 1).saturating_sub(seen).min(rows.len() - seen);
            top = menu_top(&question, &format!("{} of {}", at + 1, rows.len()), width, &lk);
            rows = rows.split_off(from);
            rows.truncate(seen);
        }
        fit(vec![Part(0, vec![top]), Part(2, target), Part(0, rows), Part(4, rule), Part(1, said), Part(0, end)], most)
    }

    /// The servers it is about, one for each place.
    pub(super) fn doomed_servers(&self) -> impl Iterator<Item = &Listed> {
        let mut at: Vec<usize> = self.doomed.iter().map(|doomed| doomed.server).collect();
        at.dedup();
        at.into_iter().map(|at| &self.list[at])
    }

    /// The keys that go with it, the project's file that others have too, and what stays.
    fn what_goes(&self, width: usize, lk: &Look) -> Vec<String> {
        let mut said = Vec::new();
        let going = self.doomed.iter().filter(|doomed| !doomed.spared).filter_map(|doomed| Some((self.list[doomed.server].place, self.list[doomed.server].by(doomed.provider)?)));
        let (places, gone): (Vec<Place>, Vec<&Held>) = going.unzip();
        let mut values: Vec<String> = gone.iter().flat_map(|held| &held.values).map(|name| clean(name)).collect();
        values.sort();
        values.dedup();
        if !values.is_empty() {
            said.push(format!("{} {} too, with what {} set to. Kael keeps no copy.", values.join(", "), if values.len() > 1 { "go" } else { "goes" }, if values.len() > 1 { "they are" } else { "it is" }));
        }
        if values.is_empty() && gone.iter().any(|held| held.target.contains("••••")) {
            said.push("The key in it goes too. Kael keeps no copy.".into());
        }
        let is_shared = |(place, held): (&Place, &&Held)| *place == Place::Project && held.file.as_deref().is_some_and(|file| file.ends_with(held.provider.project_file()));
        if places.iter().zip(&gone).any(is_shared) {
            said.push("The project's file is shared in git: once you commit it, it is gone for the others too.".into());
        }
        let mut files: Vec<String> = self.doomed_servers().flat_map(|server| self.stays(server)).map(|held| self.file(held)).collect();
        files.dedup();
        if !files.is_empty() {
            said.push(format!("It stays in {}: take it out there by hand.", files.join(" and ")));
        }
        said.iter().flat_map(|line| wrap_to_width(line, width)).map(|line| lk.faint(&line)).collect()
    }
}
