use super::{cell, clean, detail_view::title, fit, McpPicker, Part};
use crate::render::look::{dashed, key_rows, marker, menu_top, Look, Role};
use crate::render::{truncate_to_width, wrap_to_width, Style};
use kael_backend::infrastructure::mcp_list::{Held, Place};

impl McpPicker {
    /// The question: which files it goes from, each with a tick, and what goes with it.
    pub(super) fn render_delete(&self, at: usize, width: usize, most: usize, style: Style) -> Vec<String> {
        let lk = Look::new(style);
        let Some(first) = self.doomed.first() else { return Vec::new() };
        let first_server = first.server;
        let places: Vec<Place> = self.doomed.iter().map(|doomed| self.list[doomed.server].place).collect();
        let several = places.iter().any(|place| *place != places[0]);
        let right = if several { "in more than one place" } else { title(places[0]) };
        let top = menu_top(&format!("delete {}?", clean(&self.list[first.server].name)), right, width, &lk);
        let target = std::iter::once(String::new()).chain(wrap_to_width(&clean(self.list[first.server].target()), width).iter().map(|line| lk.secondary(line))).collect();
        let of = |doomed: &super::Doomed| self.list[doomed.server].by(doomed.provider);
        let row = |(row, doomed): (usize, &super::Doomed)| {
            let (here, held) = (row == at, of(doomed));
            let role = if here { Role::Ink } else { Role::Secondary };
            let tick = if doomed.spared { lk.faint("○") } else { lk.alert("✗") };
            let end = if doomed.spared { "stays in" } else { "goes from" };
            let mut file = held.map(|held| self.file(held)).unwrap_or_default();
            if several {
                file = format!("{file}, for {}", title(self.list[doomed.server].place));
            }
            let first = truncate_to_width(&format!("{}{tick} {}  {}", lk.paint(role, marker(here)), lk.paint(role, &cell(doomed.provider.name(), self.provider_width())), lk.faint(&format!("{end} {file}"))), width);
            let other = held.filter(|held| held.target != self.list[first_server].target()).map(|held| self.under(&held.target, Role::Secondary, width, &lk));
            std::iter::once(first).chain(other.unwrap_or_default()).collect::<Vec<_>>()
        };
        let rows = std::iter::once(String::new()).chain(self.doomed.iter().enumerate().flat_map(row)).collect();
        let gone: Vec<&Held> = self.doomed.iter().filter(|doomed| !doomed.spared).filter_map(of).collect();
        let said = self.what_goes(&gone, width, &lk);
        let yes = if gone.len() > 1 { format!("delete from {}", gone.len()) } else { "delete".into() };
        let mut pairs = vec![("y", yes.as_str()), ("space", "leave one out"), ("n", "keep it")];
        if self.doomed.len() < 2 {
            pairs.remove(1);
        }
        if gone.is_empty() {
            pairs.remove(0);
        }
        let end = key_rows(&pairs, width, &lk);
        let rule = vec![dashed(width, &lk)];
        fit(vec![Part(0, vec![top]), Part(2, target), Part(0, rows), Part(4, rule), Part(1, said), Part(0, end)], most)
    }

    /// The keys that go with it, the project's file that others have too, and what stays.
    fn what_goes(&self, gone: &[&Held], width: usize, lk: &Look) -> Vec<String> {
        let mut said = Vec::new();
        let mut values: Vec<String> = gone.iter().flat_map(|held| &held.values).map(|name| clean(name)).collect();
        values.sort();
        values.dedup();
        if !values.is_empty() {
            said.push(format!("{} {} too, with what {} set to. Kael keeps no copy.", values.join(", "), if values.len() > 1 { "go" } else { "goes" }, if values.len() > 1 { "they are" } else { "it is" }));
        }
        if values.is_empty() && gone.iter().any(|held| held.target.contains("••••")) {
            said.push("The key in it goes too. Kael keeps no copy.".into());
        }
        if gone.iter().any(|held| held.file.as_deref().is_some_and(|file| file == self.around.dir.join(held.provider.project_file()) || file.ends_with(".mcp.json"))) {
            said.push("The project's file is shared in git: once you commit it, it is gone for the others too.".into());
        }
        let stays = |doomed: &super::Doomed| self.list[doomed.server].held.iter().filter(|held| !self.list[doomed.server].can_remove(held, &self.around.dir)).collect::<Vec<_>>();
        let mut files: Vec<String> = self.doomed.iter().flat_map(stays).map(|held| self.file(held)).collect();
        files.dedup();
        if !files.is_empty() {
            said.push(format!("It stays in {}: take it out there by hand.", files.join(" and ")));
        }
        said.iter().flat_map(|line| wrap_to_width(line, width)).map(|line| lk.faint(&line)).collect()
    }
}
