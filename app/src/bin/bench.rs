use eframe::egui::{self, Event};
use std::time::Instant;
use switchly_rules::timing::Series;

#[derive(Default)]
struct Bench {
    data: [Series; 4],
    last: [Option<Instant>; 4],
    flash: bool,
    paused: bool,
}
fn sample(event: &Event, target: egui::Rect) -> bool {
    !matches!(event,Event::PointerButton{pos,..} if !target.contains(*pos))
}
impl eframe::App for Bench {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let now = Instant::now();
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Switchly · интервалы в окне, мкс");
            ui.label("Кликайте по квадрату. События одного кадра дают 0. Видимый отклик измеряйте камерой.");
            let (target,_)=ui.allocate_exact_size(egui::vec2(32.,32.),egui::Sense::hover());
        if !self.paused {
            ctx.input(|input| {
                for event in &input.events {
                    if !sample(event,target){continue} let kind = match event {
                        Event::PointerMoved(_) => 0,
                        Event::PointerButton { pressed: true, .. } => 1,
                        Event::Key {
                            pressed: true,
                            repeat: false,
                            ..
                        } => 2,
                        Event::MouseWheel { .. } => 3,
                        _ => continue,
                    };
                    if let Some(start) = self.last[kind].replace(now) {
                        self.data[kind].record((now - start).as_micros() as u64);
                    }
                    if kind > 0 {
                        self.flash = !self.flash;
                    }
                }
            });
        }

            let color = if self.flash {
                egui::Color32::WHITE
            } else {
                egui::Color32::BLACK
            };
            ui.painter().rect_filled(target,0.,color);
            if ui.button("Завершить серию").clicked() {
                self.paused = true
            }
            if ui.button("Новая серия").clicked() {
                *self = Self::default()
            }
            for (name, data) in ["Движение", "Клик", "Клавиша", "Колесо"]
                .into_iter()
                .zip(&self.data)
            {
                ui.label(format!("{name} · n = {}", data.len()));
                if self.paused
                    && let Some([m, p, h, max]) = data.summary()
                {
                    ui.label(format!("p50 {m}   p95 {p}   p99 {h}   max {max}"));
                }
            }
        });
    }
}
fn main() -> eframe::Result {
    eframe::run_native(
        "Switchly · Стенд",
        Default::default(),
        Box::new(|_| Ok(Box::<Bench>::default())),
    )
}

#[test]
fn excludes_controls() {
    let r = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(32., 32.));
    let click = |y| Event::PointerButton {
        pos: egui::pos2(10., y),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    assert!(sample(&click(10.), r));
    assert!(!sample(&click(70.), r));
}
