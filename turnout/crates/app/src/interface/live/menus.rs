use super::*;

impl TurnoutShell {
    pub(super) fn render_interactive_mode_menu(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let current = self.live.as_ref().map_or(ChatMode::Auto, |l| l.chat.mode);
        let mut items: Vec<AnyElement> = Vec::new();
        for (label, hint, mode) in [
            ("Ask", "Ask before edits & commands", ChatMode::Ask),
            ("Edit", "Allow edits, ask commands", ChatMode::Edit),
            ("Plan", "Read & plan only", ChatMode::Plan),
            ("Auto", "Run edits & commands freely", ChatMode::Auto),
        ] {
            let on = mode == current;
            items.push(
                self.cta_wrap(
                    SharedString::from(format!("mode-opt-{label}")),
                    6.0,
                    p.text.opacity(0.08),
                    menu_item(
                        &MenuRowSpec {
                            label: label.into(),
                            hint: hint.into(),
                            checked: on,
                            active: on,
                            ..MenuRowSpec::default()
                        },
                        p,
                    ),
                    cx,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(l) = &mut this.live {
                            l.chat.mode = mode;
                            l.handle.set_mode(mode);
                            l.popup = None;
                            cx.notify();
                        }
                    }),
                )
                .into_any_element(),
            );
        }
        menu_box(276.0, items, p).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    pub(super) fn render_interactive_command_menu(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(live) = &self.live else {
            return div();
        };
        let filtered = filtered_slash_commands(&live.draft);
        let mut entries = Vec::new();
        let mut last_group = "";
        for (idx, spec) in filtered.iter().enumerate() {
            if spec.group != last_group {
                last_group = spec.group;
                entries.push(CommandMenuEntry::Group(spec.group.into()));
            }
            entries.push(CommandMenuEntry::Command {
                label: spec.label.into(),
                hint: spec.hint.into(),
                command: spec.command.into(),
                active: idx == live.command_index,
            });
        }
        let model = CommandMenuModel {
            width: 540.0,
            height: 540.0,
            title: "Commands".into(),
            hint: if live.draft.starts_with('/') {
                format!("Filtering '{}'", live.draft)
            } else {
                "Type / in the box to filter".into()
            },
            keys: "↑↓ Enter Esc".into(),
            footer: "Click any command or use arrow keys + Enter".into(),
            footer_label: "Shortcut".into(),
            footer_keys: "⌘K".into(),
            entries: Vec::new(),
        };

        let mut list = div()
            .id("turnout-commands-scroll")
            .track_scroll(&live.commands_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .p(px(4.0));

        let mut cmd_idx = 0_usize;
        for entry in entries {
            match entry {
                CommandMenuEntry::Group(title) => {
                    list = list.child(
                        div()
                            .pt(px(6.0))
                            .pb(px(2.0))
                            .px(px(8.0))
                            .text_size(px(12.0))
                            .text_color(p.faint)
                            .child(SharedString::from(title)),
                    );
                }
                CommandMenuEntry::Command { label, hint, command, active } => {
                    let this_idx = cmd_idx;
                    let cmd_str = command.clone();
                    cmd_idx += 1;
                    let hover_bg = p.text.opacity(0.08);
                    let row_key = SharedString::from(format!("cmd-row-{this_idx}"));
                    let hover_key = row_key.clone();
                    let sheen = self.hover_sheen(row_key.as_ref(), 6.0, hover_bg);
                    list = list.child(
                        div()
                            .id(row_key)
                            .relative()
                            .h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .bg(if active { p.hover } else { gpui::transparent_black() })
                            .hover(move |s| s.bg(hover_bg))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(13.0))
                            .text_color(p.text)
                            .flex_none()
                            .cursor_pointer()
                            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                                this.set_hovered(hover_key.clone(), *over, cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(l) = &mut this.live {
                                        l.command_index = this_idx;
                                        let flip = Self::execute_slash(l, &cmd_str, cx);
                                        if flip {
                                            this.mode = match this.mode {
                                                ThemeMode::Dark | ThemeMode::System => ThemeMode::Light,
                                                ThemeMode::Light => ThemeMode::Dark,
                                            };
                                        }
                                        cx.notify();
                                    }
                                }),
                            )
                            .children(sheen)
                            .child(div().whitespace_nowrap().child(SharedString::from(label)))
                            .children((!hint.is_empty()).then(|| {
                                div()
                                    .text_size(px(12.0))
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(SharedString::from(hint))
                            }))
                            .child(div().flex_1())
                            .child(div().font_family(MONO).text_size(px(12.0)).text_color(p.muted).child(SharedString::from(command))),
                    );
                }
            }
        }

        div()
            .w(px(model.width))
            .h(px(model.height))
            .rounded(px(10.0))
            .bg(p.surface)
            .border_1()
            .border_color(p.line_strong)
            .overflow_hidden()
            .font_family(SANS)
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(40.0))
                    .px(px(12.0))
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(13.0))
                    .flex_none()
                    .child(div().text_color(p.text).font_weight(FontWeight::MEDIUM).child(model.title))
                    .child(div().text_size(px(12.0)).text_color(p.muted).child(model.hint))
                    .child(div().flex_1())
                    .child(kbd("↑↓", false, p))
                    .child(kbd("Enter", false, p))
                    .child(kbd("Esc", false, p)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(list)
                    .child(vertical_scrollbar(&live.commands_scroll, p)),
            )
            .child(
                div()
                    .h(px(36.0))
                    .px(px(12.0))
                    .border_t_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(p.muted)
                    .flex_none()
                    .child(model.footer)
                    .child(div().flex_1())
                    .child(model.footer_label)
                    .child(kbd(&model.footer_keys, false, p)),
            )
    }

    pub(super) fn render_interactive_model_menu(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(live) = &self.live else {
            return div();
        };
        let pin = &live.chat.pin;
        let is_auto = matches!(pin, ChatPin::Auto);

        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            self.cta_wrap_submenu(
                "model-opt-auto",
                5.0,
                p.text.opacity(0.08),
                Some(HoverSubmenu::Model(None)),
                div()
                    .py(px(5.0))
                    .px(px(8.0))
                    .rounded(px(5.0))
                    .bg(if is_auto { p.hover } else { gpui::transparent_black() })
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(p.text)
                    .child(turnout_icon(IconName::Auto, 14.0, p.text2))
                    .child(div().flex_1().child("Auto"))
                    .children(is_auto.then(|| turnout_icon(IconName::Done, 12.0, p.text))),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.chat.pin = ChatPin::Auto;
                        l.handle.set_pin(ChatPin::Auto);
                        l.popup = None;
                        l.model_submenu = None;
                        cx.notify();
                    }
                }),
            )
            .into_any_element(),
        );

        for (key, mark, label) in [
            (ProviderKey::Claude, ProviderMark::Claude, "Claude"),
            (ProviderKey::Codex, ProviderMark::Codex, "Codex"),
            (ProviderKey::Antigravity, ProviderMark::Antigravity, "Antigravity"),
            (ProviderKey::DeepSeek, ProviderMark::DeepSeek, "DeepSeek"),
            (ProviderKey::Grok, ProviderMark::Grok, "Grok"),
        ] {
            let submenu_open = live.model_submenu == Some(ModelSubmenu::Provider(key));
            let pinned_model = match pin {
                ChatPin::Model { provider, model } if *provider == key => Some(base_model_id(model).to_owned()),
                ChatPin::Provider { provider } if *provider == key => Some("Auto".to_owned()),
                _ => None,
            };
            let is_ready = live
                .chat
                .providers
                .iter()
                .find(|s| s.provider == key)
                .is_none_or(|s| s.ready);
            let opt_id = SharedString::from(format!("model-opt-{label}"));
            let active_row = submenu_open || pinned_model.is_some();
            rows.push(
                self.cta_wrap_submenu(
                    opt_id,
                    5.0,
                    p.text.opacity(0.08),
                    is_ready.then_some(HoverSubmenu::Model(Some(ModelSubmenu::Provider(key)))),
                    div()
                        .py(px(5.0))
                        .px(px(8.0))
                        .rounded(px(5.0))
                        .bg(if active_row && is_ready { p.hover } else { gpui::transparent_black() })
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(12.0))
                        .text_color(if is_ready { p.text } else { p.muted })
                        .child(brand_mark(mark, 14.0, if is_ready { p.text } else { p.muted }))
                        .child(div().flex_1().whitespace_nowrap().child(label))
                        .children(pinned_model.map(|hint| {
                            div()
                                .max_w(px(84.0))
                                .truncate()
                                .text_size(px(11.0))
                                .text_color(p.text2)
                                .child(SharedString::from(hint))
                        }))
                        .child(if is_ready {
                            turnout_icon(IconName::ChevronRight, 14.0, if active_row { p.muted } else { p.faint }).into_any_element()
                        } else {
                            div().text_size(px(11.0)).text_color(p.text2).underline().child("Set up").into_any_element()
                        }),
                    cx,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(l) = &mut this.live {
                            if is_ready {
                                l.model_submenu = Some(ModelSubmenu::Provider(key));
                            } else {
                                l.popup = None;
                                l.model_submenu = None;
                                l.settings_section = SettingsSection::ModelsAndRouting;
                                l.surface = ActiveSurface::Settings;
                            }
                            cx.notify();
                        }
                    }),
                )
                .into_any_element(),
            );
        }

        rows.push(div().h(px(1.0)).my(px(3.0)).mx(px(4.0)).bg(p.line_strong).flex_none().into_any_element());
        let effort_open = live.model_submenu == Some(ModelSubmenu::Effort);
        rows.push(
            self.cta_wrap_submenu(
                "model-opt-effort",
                5.0,
                p.text.opacity(0.08),
                Some(HoverSubmenu::Model(Some(ModelSubmenu::Effort))),
                div()
                    .py(px(5.0))
                    .px(px(8.0))
                    .rounded(px(5.0))
                    .bg(if effort_open { p.hover } else { gpui::transparent_black() })
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(p.text)
                    .child(turnout_icon(IconName::Effort, 14.0, p.text2))
                    .child(div().flex_1().child("Effort"))
                    .child(div().text_color(p.text2).child(if live.work_for_hours { "Hours" } else { live.effort }))
                    .child(turnout_icon(IconName::ChevronRight, 14.0, p.muted)),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.model_submenu = Some(ModelSubmenu::Effort);
                        cx.notify();
                    }
                }),
            )
            .into_any_element(),
        );

        let orch = live.chat.orchestrate;
        let compact_switch = div()
            .w(px(22.0))
            .h(px(13.0))
            .rounded(px(8.0))
            .p(px(2.0))
            .bg(if orch { p.text } else { p.line_strong })
            .flex()
            .items_center()
            .justify_end()
            .when(!orch, |el| el.justify_start())
            .flex_none()
            .child(
                div()
                    .size(px(9.0))
                    .rounded(px(6.0))
                    .bg(if orch { p.bg } else { p.muted }),
            );
        rows.push(
            self.cta_wrap(
                "model-opt-orchestrate",
                5.0,
                p.text.opacity(0.08),
                div()
                    .py(px(5.0))
                    .px(px(8.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(p.text)
                    .child(turnout_icon(IconName::Orchestrate, 14.0, p.text2))
                    .child(div().flex_1().child("Orchestrate"))
                    .child(compact_switch),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        let next = !l.chat.orchestrate;
                        l.chat.orchestrate = next;
                        l.handle.set_orchestrate(next);
                        cx.notify();
                    }
                }),
            )
            .into_any_element(),
        );

        let primary = div()
            .w(px(208.0))
            .p(px(4.0))
            .rounded(px(9.0))
            .bg(p.raised)
            .border_1()
            .border_color(p.line_strong)
            .shadow_lg()
            .font_family(SANS)
            .flex()
            .flex_col()
            .gap(px(1.0))
            .children(rows);
        let mut wrap = div()
            .flex()
            .items_end()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(primary);

        if let Some(sub) = live.model_submenu {
            let bottom_pad = match sub {
                ModelSubmenu::Effort | ModelSubmenu::Provider(ProviderKey::Grok) => 0.0,
                ModelSubmenu::Provider(ProviderKey::Claude) => 104.0,
                ModelSubmenu::Provider(ProviderKey::Codex) => 78.0,
                ModelSubmenu::Provider(ProviderKey::Antigravity) => 52.0,
                ModelSubmenu::Provider(ProviderKey::DeepSeek) => 26.0,
            };
            wrap = wrap.child(div().pl(px(6.0)).pb(px(bottom_pad)).child(self.render_model_submenu(sub, p, cx)));
        }
        wrap
    }

    pub(super) fn render_model_submenu(&self, sub: ModelSubmenu, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(live) = &self.live else {
            return div();
        };
        let mut items: Vec<AnyElement> = Vec::new();
        match sub {
            ModelSubmenu::Provider(provider) => {
                let is_provider_auto = matches!(&live.chat.pin, ChatPin::Provider { provider: k } if *k == provider);
                items.push(
                    self.cta_wrap(
                        SharedString::from(format!("sub-auto-{provider:?}")),
                        5.0,
                        p.text.opacity(0.08),
                        div()
                            .py(px(5.0))
                            .px(px(8.0))
                            .rounded(px(5.0))
                            .bg(if is_provider_auto { p.hover } else { gpui::transparent_black() })
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(12.0))
                            .text_color(p.text)
                            .child(div().flex_1().truncate().child("Auto"))
                            .children(is_provider_auto.then(|| turnout_icon(IconName::Done, 12.0, p.text))),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(l) = &mut this.live {
                                let next = ChatPin::Provider { provider };
                                l.chat.pin = next.clone();
                                l.handle.set_pin(next);
                                l.popup = None;
                                l.model_submenu = None;
                                cx.notify();
                            }
                        }),
                    )
                    .into_any_element(),
                );
                let groups = grouped_provider_models(&live.chat.models, provider);
                if !groups.is_empty() {
                    items.push(div().h(px(1.0)).my(px(3.0)).mx(px(4.0)).bg(p.line_strong).flex_none().into_any_element());
                }
                for (base, variants) in groups {
                    let is_checked = matches!(
                        &live.chat.pin,
                        ChatPin::Model { provider: k, model } if *k == provider && base_model_id(model) == base
                    );
                    let resolved = resolve_model_for_effort(&base, &variants, live.effort);
                    items.push(
                        self.cta_wrap(
                            SharedString::from(format!("sub-model-{base}")),
                            5.0,
                            p.text.opacity(0.08),
                            div()
                                .py(px(5.0))
                                .px(px(8.0))
                                .rounded(px(5.0))
                                .bg(if is_checked { p.hover } else { gpui::transparent_black() })
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(12.0))
                                .text_color(p.text)
                                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(base)))
                                .children(is_checked.then(|| turnout_icon(IconName::Done, 12.0, p.text))),
                            cx,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(l) = &mut this.live {
                                    let next = ChatPin::Model {
                                        provider,
                                        model: resolved.clone(),
                                    };
                                    l.chat.pin = next.clone();
                                    l.handle.set_pin(next);
                                    l.popup = None;
                                    l.model_submenu = None;
                                    cx.notify();
                                }
                            }),
                        )
                        .into_any_element(),
                    );
                }
                div()
                    .relative()
                    .w(px(210.0))
                    .p(px(4.0))
                    .rounded(px(9.0))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.line_strong)
                    .shadow_lg()
                    .font_family(SANS)
                    .child(
                        div()
                            .id("model-submenu-scroll")
                            .track_scroll(&live.model_submenu_scroll)
                            .max_h(px(260.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .children(items),
                    )
                    .child(vertical_scrollbar(&live.model_submenu_scroll, p))
            }
            ModelSubmenu::Effort => {
                for (level, hint) in [
                    ("Default", "Model decides"),
                    ("Auto", "Follows the model"),
                ] {
                    let checked = !live.work_for_hours && live.effort == level;
                    items.push(
                        self.cta_wrap(
                            SharedString::from(format!("sub-effort-{level}")),
                            6.0,
                            p.text.opacity(0.08),
                            menu_item(
                                &MenuRowSpec {
                                    label: level.into(),
                                    hint: hint.into(),
                                    checked,
                                    active: checked,
                                    ..MenuRowSpec::default()
                                },
                                p,
                            ),
                            cx,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(l) = &mut this.live {
                                    l.work_for_hours = false;
                                    l.effort = level;
                                    sync_pinned_model_effort(l);
                                    l.popup = None;
                                    l.model_submenu = None;
                                }
                                this.persist_prefs();
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                    );
                }
                items.push(menu_divider(p).into_any_element());
                for level in ["Low", "Medium", "High"] {
                    let checked = !live.work_for_hours && live.effort == level;
                    items.push(
                        self.cta_wrap(
                            SharedString::from(format!("sub-effort-{level}")),
                            6.0,
                            p.text.opacity(0.08),
                            menu_item(
                                &MenuRowSpec {
                                    label: level.into(),
                                    checked,
                                    active: checked,
                                    ..MenuRowSpec::default()
                                },
                                p,
                            ),
                            cx,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(l) = &mut this.live {
                                    l.work_for_hours = false;
                                    l.effort = level;
                                    sync_pinned_model_effort(l);
                                    l.popup = None;
                                    l.model_submenu = None;
                                }
                                this.persist_prefs();
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                    );
                }
                items.push(menu_divider(p).into_any_element());
                let wfh = live.work_for_hours;
                let wfh_switch = div()
                    .w(px(22.0))
                    .h(px(13.0))
                    .rounded(px(8.0))
                    .p(px(2.0))
                    .bg(if wfh { p.text } else { p.line_strong })
                    .flex()
                    .items_center()
                    .justify_end()
                    .when(!wfh, |el| el.justify_start())
                    .flex_none()
                    .child(div().size(px(9.0)).rounded(px(6.0)).bg(if wfh { p.bg } else { p.muted }));
                items.push(
                    self.cta_wrap(
                        "sub-effort-work-for-hours",
                        6.0,
                        p.text.opacity(0.08),
                        div()
                            .min_h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(13.0))
                            .text_color(p.text)
                            .child(div().flex_1().child("Work for hours"))
                            .child(wfh_switch),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(l) = &mut this.live {
                                l.work_for_hours = !l.work_for_hours;
                            }
                            this.persist_prefs();
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                );
                items.push(
                    div()
                        .px(px(8.0))
                        .pt(px(2.0))
                        .pb(px(4.0))
                        .text_size(px(11.5))
                        .text_color(p.muted)
                        .child("Codex only. Replaces the effort level.")
                        .into_any_element(),
                );
                div()
                    .w(px(250.0))
                    .p(px(6.0))
                    .rounded(px(12.0))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.line_strong)
                    .shadow_lg()
                    .font_family(SANS)
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .children(items)
            }
        }
    }

    pub(super) fn render_interactive_session_menu(
        &self,
        context_percent: u8,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(live) = &self.live else {
            return menu_box(300.0, Vec::new(), p);
        };
        let session_key = live.current_session_key();
        let is_pinned = live.pinned_sessions.contains(&session_key);
        let current_tag = live.session_tags.get(&session_key).cloned().unwrap_or_default();
        let show_reasoning = live.show_reasoning;
        let verify_mode = live.verify_mode;
        let active_sub = live.session_submenu;
        let pct = context_percent.min(100);
        let pct_label = SharedString::from(format!("{pct}% full"));
        let bar_ratio = f32::from(pct) / 100.0;

        let compact_meter = self
            .cta_wrap_submenu(
                "session-act-compact",
                6.0,
                p.text.opacity(0.06),
                Some(HoverSubmenu::Session(None)),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .pt(px(6.0))
                    .px(px(8.0))
                    .pb(px(8.0))
                    .rounded(px(6.0))
                    .bg(p.hover)
                    .text_size(px(13.0))
                    .text_color(p.text)
                    .child(
                        div()
                            .h(px(16.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(turnout_icon(IconName::Layers, 13.0, p.text))
                            .child(div().flex_1().child("Compact the chat"))
                            .child(div().text_size(px(12.0)).text_color(p.text2).child(pct_label)),
                    )
                    .child(
                        div()
                            .ml(px(24.0))
                            .h(px(3.0))
                            .rounded(px(2.0))
                            .bg(p.line_strong)
                            .child(div().h(px(3.0)).w(gpui::relative(bar_ratio)).rounded(px(2.0)).bg(p.text2)),
                    )
                    .child(
                        div()
                            .ml(px(24.0))
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(p.muted)
                            .child("Sums up the chat so far and carries on in a fresh one with more room"),
                    ),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.popup = None;
                        l.session_submenu = None;
                        let _ = Self::execute_slash(l, "/compact", cx);
                        cx.notify();
                    }
                }),
            )
            .into_any_element();

        let reasoning_switch = self
            .cta_wrap_submenu(
                "session-act-reasoning",
                6.0,
                p.text.opacity(0.08),
                Some(HoverSubmenu::Session(None)),
                div()
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(13.0))
                    .text_color(p.text)
                    .child(turnout_icon(IconName::Brain, 13.0, p.text2))
                    .child(div().flex_1().child("Show the model's reasoning"))
                    .child(switch_pill(show_reasoning, false, p)),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.show_reasoning = !l.show_reasoning;
                    }
                    this.persist_prefs();
                    cx.notify();
                }),
            )
            .into_any_element();

        let check_changes = self
            .cta_wrap_submenu(
                "session-act-verify",
                6.0,
                p.text.opacity(0.08),
                Some(HoverSubmenu::Session(Some(SessionSubmenu::Verify))),
                div()
                    .py(px(6.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(if active_sub == Some(SessionSubmenu::Verify) {
                        p.hover
                    } else {
                        gpui::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(turnout_icon(IconName::Plan, 13.0, p.text2))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(div().text_size(px(13.0)).text_color(p.text).child("Check each turn's changes"))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(15.0))
                                    .text_color(p.muted)
                                    .child(verify_mode.subtitle()),
                            ),
                    )
                    .child(turnout_icon(IconName::ChevronRight, 13.0, p.muted)),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.session_submenu = if l.session_submenu == Some(SessionSubmenu::Verify) {
                            None
                        } else {
                            Some(SessionSubmenu::Verify)
                        };
                        cx.notify();
                    }
                }),
            )
            .into_any_element();

        let items: Vec<AnyElement> = vec![
            self.cta_wrap(
                "session-act-rename",
                6.0,
                p.text.opacity(0.08),
                menu_item(
                    &MenuRowSpec {
                        label: "Rename".into(),
                        icon: Some(IconName::Edit),
                        ..MenuRowSpec::default()
                    },
                    p,
                ),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.popup = None;
                        l.session_submenu = None;
                        let current = l.chat.title.clone().unwrap_or_default();
                        let next_draft = if current.is_empty() {
                            "/rename ".to_owned()
                        } else {
                            format!("/rename {current}")
                        };
                        let end = next_draft.len();
                        l.draft = next_draft;
                        l.cursor = end;
                        l.anchor = "/rename ".len();
                        l.marked = None;
                        window.focus(&l.focus, cx);
                        cx.notify();
                    }
                }),
            )
            .into_any_element(),
            self.cta_wrap(
                "session-act-pin",
                6.0,
                p.text.opacity(0.08),
                menu_item(
                    &MenuRowSpec {
                        label: if is_pinned { "Unpin from top".into() } else { "Pin to the top".into() },
                        icon: Some(IconName::Pin),
                        checked: is_pinned,
                        ..MenuRowSpec::default()
                    },
                    p,
                ),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    let msg = if let Some(l) = &mut this.live {
                        l.popup = None;
                        l.session_submenu = None;
                        let key = l.current_session_key();
                        if l.pinned_sessions.remove(&key) {
                            "Unpinned session"
                        } else {
                            l.pinned_sessions.insert(key);
                            "Pinned to the top"
                        }
                    } else {
                        return;
                    };
                    this.show_toast(msg, cx);
                }),
            )
            .into_any_element(),
            self.cta_wrap_submenu(
                "session-act-tag",
                6.0,
                p.text.opacity(0.08),
                Some(HoverSubmenu::Session(Some(SessionSubmenu::Tag))),
                menu_item(
                    &MenuRowSpec {
                        label: "Add a tag".into(),
                        icon: Some(IconName::Tag),
                        hint: if current_tag.is_empty() {
                            SharedString::default()
                        } else {
                            SharedString::from(format!("#{current_tag}"))
                        },
                        active: active_sub == Some(SessionSubmenu::Tag),
                        ..MenuRowSpec::default()
                    },
                    p,
                ),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.session_submenu = if l.session_submenu == Some(SessionSubmenu::Tag) {
                            None
                        } else {
                            Some(SessionSubmenu::Tag)
                        };
                        cx.notify();
                    }
                }),
            )
            .into_any_element(),
            menu_divider(p).into_any_element(),
            compact_meter,
            reasoning_switch,
            check_changes,
            menu_divider(p).into_any_element(),
            self.cta_wrap(
                "session-act-copy",
                6.0,
                p.text.opacity(0.08),
                menu_item(
                    &MenuRowSpec {
                        label: "Copy the last answer".into(),
                        icon: Some(IconName::Copy),
                        ..MenuRowSpec::default()
                    },
                    p,
                ),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.popup = None;
                        l.session_submenu = None;
                        let _ = Self::execute_slash(l, "/copy", cx);
                    }
                    this.show_toast("Copied last answer", cx);
                }),
            )
            .into_any_element(),
            self.cta_wrap(
                "session-act-markdown",
                6.0,
                p.text.opacity(0.08),
                menu_item(
                    &MenuRowSpec {
                        label: "Save as Markdown".into(),
                        icon: Some(IconName::Download),
                        ..MenuRowSpec::default()
                    },
                    p,
                ),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.popup = None;
                        l.session_submenu = None;
                    }
                    this.prompt_save_markdown(cx);
                }),
            )
            .into_any_element(),
            self.cta_wrap(
                "session-act-terminal",
                6.0,
                p.text.opacity(0.08),
                menu_item(
                    &MenuRowSpec {
                        label: "Open in the terminal".into(),
                        icon: Some(IconName::Terminal),
                        ..MenuRowSpec::default()
                    },
                    p,
                ),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.popup = None;
                        l.session_submenu = None;
                        open_in_terminal(&l.chat.workspace);
                        cx.notify();
                    }
                }),
            )
            .into_any_element(),
            self.cta_wrap(
                "session-act-archive",
                6.0,
                p.text.opacity(0.08),
                menu_item(
                    &MenuRowSpec {
                        label: "Archive".into(),
                        icon: Some(IconName::Archive),
                        ..MenuRowSpec::default()
                    },
                    p,
                ),
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.popup = None;
                        l.session_submenu = None;
                        let key = l.current_session_key();
                        l.archived_sessions.insert(key);
                        l.staged.clear();
                        l.handle.new_session();
                    }
                    this.show_toast("Session archived", cx);
                }),
            )
            .into_any_element(),
        ];
        menu_box(300.0, items, p).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    pub(super) fn render_interactive_session_submenu(
        &self,
        sub: SessionSubmenu,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(live) = &self.live else {
            return menu_box(210.0, Vec::new(), p);
        };
        let items: Vec<AnyElement> = match sub {
            SessionSubmenu::Verify => VerifyMode::ALL
                .into_iter()
                .map(|mode| {
                    let active = live.verify_mode == mode;
                    let id = SharedString::from(format!("session-verify-{}", mode.as_str()));
                    self.cta_wrap(
                        id,
                        6.0,
                        p.text.opacity(0.08),
                        menu_item(
                            &MenuRowSpec {
                                label: mode.label().into(),
                                checked: active,
                                active,
                                ..MenuRowSpec::default()
                            },
                            p,
                        ),
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(l) = &mut this.live {
                                l.verify_mode = mode;
                                l.session_submenu = None;
                            }
                            this.persist_prefs();
                            cx.notify();
                        }),
                    )
                    .into_any_element()
                })
                .collect(),
            SessionSubmenu::Tag => {
                let key = live.current_session_key();
                let current = live.session_tags.get(&key).map(String::as_str);
                let mut rows: Vec<AnyElement> = ["bug", "feature", "review", "refactor", "docs"]
                    .into_iter()
                    .map(|tag| {
                        let active = current == Some(tag);
                        let id = SharedString::from(format!("session-tag-{tag}"));
                        self.cta_wrap(
                            id,
                            6.0,
                            p.text.opacity(0.08),
                            menu_item(
                                &MenuRowSpec {
                                    label: format!("#{tag}").into(),
                                    checked: active,
                                    active,
                                    ..MenuRowSpec::default()
                                },
                                p,
                            ),
                            cx,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(l) = &mut this.live {
                                    let k = l.current_session_key();
                                    l.session_tags.insert(k, tag.to_owned());
                                    l.popup = None;
                                    l.session_submenu = None;
                                }
                                this.show_toast(format!("Tagged #{tag}"), cx);
                            }),
                        )
                        .into_any_element()
                    })
                    .collect();
                if current.is_some() {
                    rows.push(menu_divider(p).into_any_element());
                    rows.push(
                        self.cta_wrap(
                            "session-tag-clear",
                            6.0,
                            p.text.opacity(0.08),
                            menu_item(
                                &MenuRowSpec {
                                    label: "Remove tag".into(),
                                    danger: true,
                                    ..MenuRowSpec::default()
                                },
                                p,
                            ),
                            cx,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(l) = &mut this.live {
                                    let k = l.current_session_key();
                                    l.session_tags.remove(&k);
                                    l.popup = None;
                                    l.session_submenu = None;
                                }
                                this.show_toast("Tag removed", cx);
                            }),
                        )
                        .into_any_element(),
                    );
                }
                rows
            }
        };
        menu_box(210.0, items, p).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    pub(super) fn render_rewind_confirm_modal(
        &self,
        pending: &PendingRewind,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let files_list = pending.files.join(", ");
        let turns_label = if pending.turns == 1 {
            "1 turn".to_owned()
        } else {
            format!("{} turns", pending.turns)
        };
        let message_id = pending.message_id;
        div()
            .absolute()
            .inset_0()
            .bg(p.bg.opacity(0.65))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        l.pending_rewind = None;
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .w(px(400.0))
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.line_strong)
                    .shadow_lg()
                    .font_family(SANS)
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child("Put files back to before this turn?"),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(19.0))
                            .text_color(p.text2)
                            .child(format!(
                                "Rewinds {files_list} and {turns_label} to the checkpoint before this turn."
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.0))
                            .pt(px(4.0))
                            .child(
                                self.cta_wrap(
                                    "rewind-cancel",
                                    6.0,
                                    p.text.opacity(0.08),
                                    button("Cancel", ButtonVariant::Ghost, None, None, p),
                                    cx,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(l) = &mut this.live {
                                            l.pending_rewind = None;
                                            cx.notify();
                                        }
                                    }),
                                ),
                            )
                            .child(
                                self.cta_wrap(
                                    "rewind-confirm",
                                    6.0,
                                    p.text.opacity(0.12),
                                    button("Put files back", ButtonVariant::Primary, Some(IconName::Rewind), None, p),
                                    cx,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let Some(rx) = this.live.as_mut().map(|l| {
                                            l.pending_rewind = None;
                                            l.handle.rewind(message_id)
                                        }) else {
                                            return;
                                        };
                                        cx.notify();
                                        cx.spawn(async move |weak, cx| {
                                            let res = rx.await;
                                            let _ = weak.update(cx, |shell, cx| {
                                                let msg = match res {
                                                    Ok(Ok(report)) => {
                                                        if let Some(l) = &mut shell.live {
                                                            l.chat = l.handle.chat_state();
                                                            LiveUiState::spawn_diff_refresh(&l.handle, l.chat.workspace.clone(), None, cx);
                                                        }
                                                        let count = report.files.len();
                                                        format!(
                                                            "Restored {count} {}",
                                                            if count == 1 { "file" } else { "files" }
                                                        )
                                                    }
                                                    Ok(Err(err)) => format!("Could not rewind: {err}"),
                                                    Err(_) => "Could not rewind".to_owned(),
                                                };
                                                shell.show_toast(msg, cx);
                                            });
                                        })
                                        .detach();
                                    }),
                                ),
                            ),
                    ),
            )
    }
}
