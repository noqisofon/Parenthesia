//! Parenthesia 最小プロトタイプ。
//! Scheme (Steel) -> コマンドキュー -> Bevy システム(毎フレーム処理) の流れ。

mod clock;
mod dialogue;
mod npc;
mod script;
mod talk;

use bevy::prelude::*;

use clock::{ClockPlugin, GameClock};
use npc::{Schedule, find_npc_by_name, follow_schedule, spawn_npc};
use script::{CommandQueue, ScriptCommand, load_script};
use talk::{Dialogue, GlobalAliases, TalkPlugin};

/// 同梱の日本語フォント(M PLUS 1p, SIL Open Font License 1.1)。assets/ からの相対パス。
const FONT_PATH: &str = "fonts/MPLUS1p-Regular.ttf";

/// 画面の文字に使うフォント。同梱フォントを優先し、ない字形はシステムフォントで補う。
#[derive(Resource)]
pub struct GameFont(Handle<Font>);

impl GameFont {
    pub fn text_font(&self, size: f32) -> TextFont {
        TextFont {
            font: FontSource::List(vec![self.0.clone().into(), FontSource::sans_serif()]),
            font_size: size.into(),
            ..default()
        }
    }
}

fn main() {
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Parenthesia".into(),
                        ..default()
                    }),
                    ..default()
                })
                // スクリプトと同じく、実行時のカレントディレクトリや実行ファイルの場所に依存しない
                .set(AssetPlugin {
                    file_path: concat!(env!("CARGO_MANIFEST_DIR"), "/assets").into(),
                    ..default()
                }),
        )
        .init_resource::<CommandQueue>()
        // フォントは他の Startup システムより先に必要なので、プラグイン追加前に PreStartup で読む
        .add_systems(PreStartup, load_font)
        .add_plugins((ClockPlugin, TalkPlugin))
        .add_systems(Startup, (setup_camera, load_script))
        .add_systems(
            Update,
            (process_commands, follow_schedule)
                .chain()
                .after(clock::tick_clock),
        )
        .run();
}

fn load_font(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(GameFont(assets.load(FONT_PATH)));
}

fn setup_camera(mut commands: Commands) {
    commands.spawn(Camera2d);
}

/// 毎フレーム、キューのコマンドを処理する。
/// 同一フレーム内の spawn -> set-schedule を解決できるよう、World を直接使う。
fn process_commands(world: &mut World) {
    let pending = world.resource::<CommandQueue>().take();
    for cmd in pending {
        match cmd {
            ScriptCommand::SpawnNpc { name, x, y } => spawn_npc(world, name, x, y),
            ScriptCommand::SetSchedule { name, entries } => match find_npc_by_name(world, &name) {
                Some(e) if !entries.is_empty() => {
                    info!("set-schedule: {name} ({} 件)", entries.len());
                    world.entity_mut(e).insert(Schedule(entries));
                }
                Some(e) => {
                    info!("set-schedule: {name} の日課を解除");
                    world.entity_mut(e).remove::<Schedule>();
                }
                None => warn!("set-schedule: NPC「{name}」が見つかりません"),
            },
            ScriptCommand::SetDialogue { name, table } => match find_npc_by_name(world, &name) {
                Some(e) => {
                    info!("set-dialogue: {name}");
                    world.entity_mut(e).insert(Dialogue(table));
                }
                None => warn!("set-dialogue: NPC「{name}」が見つかりません"),
            },
            ScriptCommand::SetKeywordAliases(aliases) => {
                let mut global = world.resource_mut::<GlobalAliases>();
                for (alias, topic) in &aliases {
                    global.0.insert(alias, topic);
                }
                info!("set-keyword-aliases: {} 件", aliases.len());
            }
            ScriptCommand::TalkTo { name } => match find_npc_by_name(world, &name) {
                Some(e) => {
                    info!("talk-to: {name}");
                    talk::start_conversation(world, e, name);
                }
                None => warn!("talk-to: NPC「{name}」が見つかりません"),
            },
            ScriptCommand::SayKeyword { text } => {
                info!("say-keyword: {text}");
                talk::say_keyword(world, &text);
            }
            ScriptCommand::EndConversation => {
                info!("end-conversation");
                talk::end_conversation(world);
            }
            ScriptCommand::SetTimeScale(scale) => {
                info!("set-time-scale: {scale}");
                world.resource_mut::<GameClock>().scale = scale;
            }
            ScriptCommand::SetTime { minutes } => {
                info!("set-time: {minutes} 分");
                world.resource_mut::<GameClock>().minutes = minutes;
            }
        }
    }
}
