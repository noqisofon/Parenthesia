//! ゲーム内時計。日数を数え、時の流れの速さを変えられる。

use bevy::prelude::*;

use crate::GameFont;
use crate::script::{CommandQueue, ScriptCommand};
use crate::talk::Conversation;

pub const MINUTES_PER_DAY: f32 = 24.0 * 60.0;
/// ゲーム開始時刻(分)。5:50 開始にして、日課の最初の切り替え(6時)がすぐ見えるようにしている。
const START_MINUTES: f32 = 5.0 * 60.0 + 50.0;
/// F1/F2 で切り替える時の速さ(現実1秒あたりのゲーム内分数)。
const TIME_SCALE_PRESETS: [f32; 5] = [1.0, 10.0, 60.0, 300.0, 1200.0];

#[derive(Resource, Debug, Clone, PartialEq)]
pub struct GameClock {
    /// その日の経過分(0.0..1440.0)。
    pub minutes: f32,
    /// 何日目か(1始まり)。
    pub day: u32,
    /// 現実1秒あたりのゲーム内分数。
    pub scale: f32,
}

impl Default for GameClock {
    fn default() -> Self {
        Self {
            minutes: START_MINUTES,
            day: 1,
            scale: 1.0,
        }
    }
}

impl GameClock {
    /// ゲーム内時間を進める。日をまたいだら日数を増やす。
    pub fn advance(&mut self, game_minutes: f32) {
        let total = self.minutes + game_minutes.max(0.0);
        let days = (total / MINUTES_PER_DAY).floor();
        self.day += days as u32;
        self.minutes = total - days * MINUTES_PER_DAY;
    }

    pub fn hour(&self) -> f32 {
        self.minutes / 60.0
    }
}

#[derive(Component)]
struct ClockText;

pub struct ClockPlugin;

impl Plugin for ClockPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GameClock>()
            .add_systems(Startup, setup_clock_ui)
            .add_systems(Update, (time_scale_keys, tick_clock, update_clock_text));
    }
}

fn setup_clock_ui(mut commands: Commands, font: Res<GameFont>) {
    commands.spawn((
        ClockText,
        Text::new(""),
        font.text_font(18.0),
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(8.0),
            right: Val::Px(12.0),
            ..default()
        },
    ));
}

/// 会話中は時を止める(ウルティマと同じ)。
pub fn tick_clock(time: Res<Time>, conv: Res<Conversation>, mut clock: ResMut<GameClock>) {
    if conv.is_active() {
        return;
    }
    let scale = clock.scale;
    clock.advance(time.delta_secs() * scale);
}

/// F1 で遅く、F2 で速く。ランタイムも Scheme と同じ set-time-scale コマンドを積む。
fn time_scale_keys(
    keys: Res<ButtonInput<KeyCode>>,
    clock: Res<GameClock>,
    queue: Res<CommandQueue>,
) {
    let step: isize = if keys.just_pressed(KeyCode::F1) {
        -1
    } else if keys.just_pressed(KeyCode::F2) {
        1
    } else {
        return;
    };
    let current = TIME_SCALE_PRESETS
        .iter()
        .position(|&s| s >= clock.scale)
        .unwrap_or(TIME_SCALE_PRESETS.len() - 1) as isize;
    let next = (current + step).clamp(0, TIME_SCALE_PRESETS.len() as isize - 1) as usize;
    queue.push(ScriptCommand::SetTimeScale(TIME_SCALE_PRESETS[next]));
}

fn update_clock_text(
    clock: Res<GameClock>,
    mut last: Local<Option<(u32, u32, u32)>>,
    mut q: Query<&mut Text, With<ClockText>>,
) {
    let total = clock.minutes as u32;
    let key = (clock.day, total, clock.scale.to_bits());
    if *last == Some(key) {
        return;
    }
    *last = Some(key);
    let formatted = format!(
        "{}日目 {:02}:{:02}  ×{}  (F1/F2: 速さ)",
        clock.day,
        total / 60,
        total % 60,
        clock.scale
    );
    for mut text in &mut q {
        text.0.clone_from(&formatted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advance_rolls_over_days() {
        let mut c = GameClock {
            minutes: 23.0 * 60.0 + 50.0,
            day: 1,
            scale: 1.0,
        };
        c.advance(5.0);
        assert_eq!((c.day, c.minutes), (1, 23.0 * 60.0 + 55.0));
        c.advance(10.0);
        assert_eq!((c.day, c.minutes), (2, 5.0));
        // 1回で数日分進んでもよい(高速モードでフレームが重いとき)
        c.advance(MINUTES_PER_DAY * 2.0);
        assert_eq!((c.day, c.minutes), (4, 5.0));
        // 負の値では戻らない
        c.advance(-100.0);
        assert_eq!((c.day, c.minutes), (4, 5.0));
    }
}
