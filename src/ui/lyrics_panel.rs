use super::*;
use crate::music::lyrics::{LyricLine, current_index};

impl Caps {
    pub(super) fn lyrics_panel(&self, s: f32, cx: &mut Context<Self>) -> AnyElement {
        let external = self.system.track();
        let internal = self.current_track.is_some();
        let following = self.settings.follow_smtc && !internal;
        let (lines, position) = self.lyric_timeline();
        let playing = self.playing();
        let source = if internal {
            self.tr("CAPS player", "内置播放器")
        } else {
            self.tr("Windows media · SMTC", "系统播放器 · SMTC")
        };
        let toggle = if internal {
            self.tr("Stop & follow system", "停止内置播放并跟随系统")
        } else if following {
            self.tr("Stop following", "停止跟随")
        } else {
            self.tr("Follow system", "跟随系统")
        };
        let header = row()
            .justify_between()
            .child(div().font_weight(SEMIBOLD).child(source))
            .child(
                button("follow-smtc", toggle, !following, s).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if this.current_track.is_some() {
                            this.stop();
                        }
                        this.settings.follow_smtc = !following;
                        this.update_system();
                        this.persist();
                        cx.notify();
                    },
                )),
            );
        let body = column()
            .flex_1()
            .min_h_0()
            .justify_center()
            .items_center()
            .gap(px(10. * s))
            .text_align(TextAlign::Center);
        let message = |heading: &'static str, detail: &'static str| {
            column()
                .items_center()
                .gap(px(10. * s))
                .px(px(16. * s))
                .child(
                    div()
                        .text_size(px(18. * s))
                        .font_weight(SEMIBOLD)
                        .child(heading),
                )
                .child(div().opacity(0.7).child(detail))
        };
        let body =
            if !following && !internal {
                body.child(message(
                    self.tr("Following is off", "已停止跟随系统"),
                    self.tr(
                        "Turn it on to look up lyrics for the current song.",
                        "开启后会自动查找系统播放器当前歌曲的歌词。",
                    ),
                ))
            } else if self.system.unavailable() {
                body.child(message(
                    self.tr("SMTC unavailable", "暂时无法读取系统播放状态"),
                    self.tr(
                        "CAPS will retry automatically.",
                        "正在自动重试，请检查系统媒体控制是否可用。",
                    ),
                ))
            } else if external.is_none() && !internal {
                body.child(message(
                    self.tr("Waiting for music", "等待播放音乐"),
                    self.tr(
                        "Play a song in an app with Windows media controls enabled.",
                        "请在音乐软件中播放歌曲，并开启系统媒体控制（SMTC）。",
                    ),
                ))
            } else if self.system.searching() || self.loading {
                body.child(message(
                    self.tr("Looking up lyrics…", "正在查找歌词…"),
                    self.tr("Matching the song and artist", "正在匹配歌名和歌手"),
                ))
            } else if lines.is_empty() {
                body.child(message(
                    self.tr("No synced lyrics", "暂无同步歌词"),
                    self.tr(
                        "Check the track details or try again later.",
                        "请检查歌曲信息和网络连接，或稍后重试。",
                    ),
                ))
            } else if let Some(position) = position {
                body.child(lyric_rows(lines, position, s))
            } else {
                body.child(div().text_color(rgb(accent())).child(self.tr(
                    "No timeline · scroll to read",
                    "播放器未提供进度，可手动滚动查看歌词",
                )))
                .child(
                    column()
                        .id("lyrics-text")
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(lines.iter().filter(|line| !line.text().is_empty()).map(
                            |line| {
                                div()
                                    .flex_shrink_0()
                                    .py(px(6. * s))
                                    .child(line.text().to_owned())
                            },
                        )),
                )
            };

        let mut panel = column()
            .flex_1()
            .min_h_0()
            .px(px(8. * s))
            .gap(px(8. * s))
            .child(header)
            .child(body);
        if internal || external.is_some() {
            let duration = if let Some(track) = external {
                track.duration
            } else {
                (self.audio.duration > 0.).then_some(self.audio.duration.round() as u64)
            };
            let mut footer = row()
                .gap(px(8. * s))
                .text_size(px(type_size(LABEL, s)))
                .font_features(tabular_figures())
                .child(div().text_color(rgb(accent())).child(if playing {
                    self.tr("Playing", "播放中")
                } else {
                    self.tr("Paused", "已暂停")
                }));
            if let Some(pos) = position {
                footer = footer.child(duration_label(Some(pos as u64)));
                if let Some(total) = duration.filter(|d| *d > 0) {
                    let fraction = (pos / total as f64).clamp(0., 1.) as f32;
                    footer = footer
                        .child(
                            div()
                                .flex_1()
                                .h(px(3. * s))
                                .bg(rgba(track_tint()))
                                .rounded_full()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(fraction))
                                        .bg(rgb(accent()))
                                        .rounded_full(),
                                ),
                        )
                        .child(duration_label(duration));
                }
            }
            if external.is_some() && !self.system.searching() {
                footer = footer.child(
                    button("reload-lyrics", self.tr("Retry", "重新查找"), false, s).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.system.reload();
                            cx.notify();
                        }),
                    ),
                );
            }
            panel = panel.child(footer);
        }
        panel.into_any_element()
    }
}

/// Keep the current cue at the same height through intros, gaps and outros.
fn lyric_rows(lines: &[LyricLine], position: f64, s: f32) -> Div {
    let current = current_index(lines, position).map_or(-1, |i| i as isize);
    column().w_full().children((-2isize..=2).map(|offset| {
        let line = usize::try_from(current + offset)
            .ok()
            .and_then(|index| lines.get(index))
            .map_or("", LyricLine::text);
        let slot = column().w_full().justify_center().overflow_hidden();
        if offset == 0 {
            slot.h(px(76. * s))
                .text_size(px(20. * s))
                .font_weight(SEMIBOLD)
                .text_color(rgb(accent()))
                .child(if line.is_empty() { "···" } else { line }.to_owned())
        } else {
            slot.h(px(34. * s))
                .text_size(px(14. * s))
                .opacity(if offset.abs() == 1 { 0.76 } else { 0.45 })
                .child(div().text_ellipsis().child(line.to_owned()))
        }
    }))
}
