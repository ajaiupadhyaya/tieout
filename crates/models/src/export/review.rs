use super::*;

impl Export<'_> {
    pub(super) fn review_inputs(&self) -> (usize, u32, Vec<(CellId, Option<usize>)>) {
        let i = self.places.pages.iter().position(|p| p.name == WORKINGS).unwrap();
        let mut rows = Vec::new();
        for id in self.m.model.ids() {
            if self.m.model.cell(id).kind != Kind::Input || !self.m.model.get(&self.m.start, id).is_finite() {
                continue;
            }
            if self.layout.live.contains_key(&id) {
                rows.extend((0..self.cases.len()).map(|index| (id, Some(index))));
            } else {
                rows.push((id, None));
            }
        }
        (i + FIRST, self.places.pages[i].end + 4, rows)
    }

    pub(super) fn input_value(&self, (id, case): (CellId, Option<usize>)) -> f64 {
        self.m.model.get(case.map_or(self.s, |i| &self.cases[i].state), id)
    }
    pub(super) fn valid_input(&self, row: (CellId, Option<usize>)) -> bool {
        let c = self.m.model.cell(row.0);
        crate::allowed(&c.key, c.unit, self.input_value(row))
    }

    // Validation dialogs do not protect pasted values or deleted cells.
    pub(super) fn input_review(&self, sheets: &mut [Worksheet]) -> Result<(), ExportError> {
        let (sheet, start, inputs) = self.review_inputs();
        let w = &mut sheets[sheet];
        for (j, label) in ["Required input", "Value", "Min", "Max", "Errors"].iter().enumerate() {
            w.write_with_format(start - 1, j as u16, *label, &strong())?;
        }
        for (r, entry @ (id, case)) in (start..).zip(inputs) {
            let c = self.m.model.cell(id);
            let (a, b) = crate::bounds(&c.key, c.unit);
            let (from, label) = if let Some(index) = case {
                let mut spot = self.layout.live[&id];
                if self.layout.yearly.iter().any(|(_, cells)| cells.iter().any(|(_, x)| *x == id)) {
                    spot.row += index as u32 + 1;
                } else {
                    spot.col += index as u16 + 1;
                }
                (format!("Cases!{}", spot.cell()), format!("{} · {}", self.cases[index].name, c.key))
            } else {
                (self.cell(sheet, id), c.key.clone())
            };
            w.write_with_format(r, 0, label, &plain())?;
            w.write_with_format(r, 1, live(from.clone(), held(c.unit, self.input_value(entry))), &plain().set_num_format(self.number(c.unit)))?;
            w.write_with_format(r, 2, held(c.unit, a), &quiet())?;
            w.write_with_format(r, 3, held(c.unit, b), &quiet())?;
            let n = r + 1;
            let domain = if c.unit == Unit::Switch { format!("B{n}*(1-B{n})") } else { format!("(C{n}>B{n})+(B{n}>D{n})") };
            w.write_with_format(
                r,
                4,
                live(format!("IFERROR(1-ISNUMBER({from})+{domain},1)"), if self.valid_input(entry) { 0. } else { 1. }),
                &plain().set_border_left(FormatBorder::Dotted),
            )?;
        }
        Ok(())
    }

    pub(super) fn peer_review(&self, w: &mut Worksheet, here: usize, top: u32) -> Result<(), ExportError> {
        let m = self.m;
        let mut row = top;
        for suffix in ["", "Ahead"] {
            for metric in &crate::comps::METRICS {
                let key = format!("Peer{}{suffix}.", metric.key);
                let peers = m.model.ids().filter(|&c| m.model.cell(c).key.starts_with(&key)).collect::<Vec<_>>();
                if peers.is_empty() {
                    continue;
                }
                if row == top {
                    w.write_with_format(row, 0, "Peer coverage · 1 included, 0 excluded", &strong())?;
                    w.write_with_format(row, 1, "Count", &strong())?;
                    for (j, &c) in peers.iter().enumerate() {
                        w.write_with_format(row, 2 + j as u16, m.model.cell(c).period.as_deref().unwrap_or(""), &strong())?;
                    }
                }
                row += 1;
                let n = row + 1;
                let name = format!("{} · {}", metric.name, if suffix.is_empty() { "LTM" } else { "Forward" });
                w.write_with_format(row, 0, name, &plain())?;
                let mut count = 0.;
                for (j, &c) in peers.iter().enumerate() {
                    let ok = f64::from(self.get(c).is_finite());
                    count += ok;
                    let text = format!("IF(ISNUMBER({}),1,0)", self.cell(here, c));
                    w.write_with_format(row, 2 + j as u16, live(text, ok), &plain().set_border_left(FormatBorder::Dotted))?;
                }
                w.write_with_format(
                    row,
                    1,
                    live(format!("SUM(C{n}:{}{n})", letters(peers.len() as u16 + 1)), count),
                    &strong().set_border_left(FormatBorder::Dotted),
                )?;
            }
        }
        Ok(())
    }
    pub(super) fn dashboard(&mut self, w: &mut Worksheet) -> Result<(), ExportError> {
        let m = self.m;
        let heading = strong().set_font_color(color(AMBER));
        w.write_url_with_format(
            HEAD,
            3,
            Url::new(format!("internal:'Cases'!B{}", cases::CHOICE + 1)).set_text("Select case →"),
            &strong().set_font_color(color(BLUE)),
        )?;
        let compared = m.compared();
        for (i, case) in self.cases.iter().take(5).enumerate() {
            let col = 5 + i as u16;
            w.write_with_format(HEAD, col, case.name.as_str(), &heading.clone().set_align(FormatAlign::Right))?;
            for (j, &id) in compared.iter().take(5).enumerate() {
                let c = m.model.cell(id);
                let row = HEAD + 1 + j as u32;
                if i == 0 {
                    let label = [
                        "Value per share",
                        "Gap to price (%)",
                        "Exit method",
                        if m.is_bank() { "Equity value" } else { "Enterprise value" },
                        if m.is_bank() { "Equity return" } else { "WACC" },
                    ][j];
                    w.write_with_format(row, 3, label, &plain())?;
                }
                let link = format!("Cases!{}{}", letters(i as u16 + 2), cases::COMPARED + 3 + j as u32);
                w.write_with_format(row, col, live(link, held(c.unit, m.model.get(&case.state, id))), &plain().set_num_format(self.number(c.unit)))?;
            }
        }
        let price = self.cell(0, m.keys.price);
        let value = self.cell(0, m.keys.value);
        w.write_with_format(HEAD + 6, 3, "Gap per share", &strong())?;
        w.write_with_format(
            HEAD + 6,
            5,
            live(format!("{value}-{price}"), self.get(m.keys.value) - self.get(m.keys.price)),
            &strong().set_border_left(FormatBorder::Dotted).set_num_format(self.number(Unit::PerShare)),
        )?;
        w.write_with_format(HEAD + 7, 3, "Refresh tables after edits. Risk and Options are static.", &quiet())?;
        if !m.is_bank() {
            w.write_with_format(HEAD, 10, "First forecast year · USD m", &strong().set_font_color(color(AMBER)))?;
            for (i, (key, label)) in [
                ("ReportedSales", "Filed sales"),
                ("ReportedEbit", "Filed EBIT"),
                ("PriorOpenSales", "Prior open sales"),
                ("OpenSales", "Open sales"),
                ("OpenEbit", "Open EBIT"),
                ("OpenMargin", "Open margin"),
                ("FlowAhead", "Open FCFF"),
            ]
            .iter()
            .enumerate()
            {
                let Some(id) = self.find(&format!("{key}.{}", m.forecast_labels[0])) else { continue };
                let row = HEAD + 1 + i as u32;
                w.write_with_format(row, 10, *label, &quiet())?;
                self.link(w, Spot { sheet: 0, row, col: 12 }, id, Style::Line, false)?;
            }
        }
        Ok(())
    }
}
