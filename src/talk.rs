//! キーワード会話の状態と画面。
//!
//! 会話の開始・発言・終了はすべて ScriptCommand(talk-to / say-keyword / end-conversation)
//! を通る。UI も Scheme と同じコマンドを積むだけで、状態を直接書き換えない。

use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input_focus::{FocusCause, FocusedInput, InputFocus};
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui_widgets::TextInput;

use crate::GameFont;
use crate::dialogue::{DialogueTable, KeywordAliases, Reply, Segment, parse_markup};
use crate::script::{CommandQueue, ScriptCommand};

/// 会話ログに残す行数。
const LOG_LINES: usize = 8;
const KEYWORD_COLOR: Color = Color::srgb(1.0, 0.85, 0.3);
const NPC_NAME_COLOR: Color = Color::srgb(0.6, 0.85, 1.0);
const PLAYER_COLOR: Color = Color::srgb(0.7, 0.7, 0.7);

/// NPC の会話テーブル。
#[derive(Component)]
pub struct Dialogue(pub DialogueTable);

/// 全 NPC 共通の別名。
#[derive(Resource, Default)]
pub struct GlobalAliases(pub KeywordAliases);

/// プレイヤーがこれまでに覚えたキーワード(覚えた順)。
#[derive(Resource, Default)]
pub struct KnownKeywords(pub Vec<String>);

#[derive(Debug, Clone, PartialEq)]
pub enum Speaker {
    Npc(String),
    Player,
    Narration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    pub speaker: Speaker,
    pub segments: Vec<Segment>,
}

/// 進行中の会話。
#[derive(Resource, Default)]
pub struct Conversation {
    /// 話し相手。None なら会話していない。
    pub partner: Option<(Entity, String)>,
    pub log: Vec<LogLine>,
    /// 別れの挨拶を表示し終え、閉じるのを待っている。
    pub closing: bool,
}

impl Conversation {
    pub fn is_active(&self) -> bool {
        self.partner.is_some()
    }

    fn push(&mut self, speaker: Speaker, text: &str) {
        self.log.push(LogLine {
            speaker,
            segments: parse_markup(text),
        });
        let overflow = self.log.len().saturating_sub(LOG_LINES);
        self.log.drain(..overflow);
    }
}

/// 返答に含まれる [キーワード] を覚える。
fn learn(known: &mut KnownKeywords, lines: &[String]) {
    for line in lines {
        for seg in parse_markup(line).into_iter().filter(|s| s.keyword) {
            if !known.0.contains(&seg.text) {
                info!("キーワードを覚えた: {}", seg.text);
                known.0.push(seg.text);
            }
        }
    }
}

/// talk-to: NPC に話しかける。
pub fn start_conversation(world: &mut World, npc: Entity, name: String) {
    let greeting = world
        .get::<Dialogue>(npc)
        .and_then(|d| d.0.greeting().map(<[String]>::to_vec));
    let mut conv = world.resource_mut::<Conversation>();
    conv.partner = Some((npc, name.clone()));
    conv.log.clear();
    conv.closing = false;
    match &greeting {
        Some(lines) => lines
            .iter()
            .for_each(|l| conv.push(Speaker::Npc(name.clone()), l)),
        None => conv.push(Speaker::Narration, &format!("{name}はこちらを見た。")),
    }
    if let Some(lines) = greeting {
        learn(&mut world.resource_mut::<KnownKeywords>(), &lines);
    }
}

/// say-keyword: 会話中の NPC にキーワードを話しかける。
pub fn say_keyword(world: &mut World, text: &str) {
    let Some((npc, name)) = world.resource::<Conversation>().partner.clone() else {
        warn!("say-keyword: 会話していません");
        return;
    };
    let reply = match world.get::<Dialogue>(npc) {
        Some(d) => d.0.reply(text, &world.resource::<GlobalAliases>().0),
        None => Reply::Unknown(Vec::new()),
    };
    let (lines, closing) = match reply {
        Reply::Lines(lines) => (lines, false),
        Reply::Bye(lines) => (lines, true),
        Reply::Unknown(lines) => (lines, false),
    };
    if closing && lines.is_empty() {
        end_conversation(world);
        return;
    }
    learn(&mut world.resource_mut::<KnownKeywords>(), &lines);

    let mut conv = world.resource_mut::<Conversation>();
    conv.push(Speaker::Player, text.trim());
    if lines.is_empty() {
        conv.push(Speaker::Narration, &format!("{name}は首をかしげた。"));
    }
    for line in &lines {
        conv.push(Speaker::Npc(name.clone()), line);
    }
    conv.closing = closing;
}

/// end-conversation: 会話を終える。
pub fn end_conversation(world: &mut World) {
    let mut conv = world.resource_mut::<Conversation>();
    conv.partner = None;
    conv.log.clear();
    conv.closing = false;
}

#[derive(Component)]
struct TalkPanel;
#[derive(Component)]
struct TalkTitle;
#[derive(Component)]
struct TalkLog;
#[derive(Component)]
struct TalkKnown;
#[derive(Component)]
struct TalkInput;

pub struct TalkPlugin;

impl Plugin for TalkPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Conversation>()
            .init_resource::<GlobalAliases>()
            .init_resource::<KnownKeywords>()
            .add_systems(Startup, setup_talk_ui)
            .add_systems(
                Update,
                (escape_ends_conversation, keep_input_focus, sync_talk_ui),
            );
    }
}

fn setup_talk_ui(mut commands: Commands, font: Res<GameFont>) {
    commands
        .spawn((
            TalkPanel,
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                right: Val::Px(12.0),
                bottom: Val::Px(12.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                padding: UiRect::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.05, 0.1, 0.97)),
        ))
        .with_children(|p| {
            p.spawn((
                TalkTitle,
                Text::new(""),
                font.text_font(16.0),
                TextColor(NPC_NAME_COLOR),
            ));
            p.spawn((
                TalkLog,
                Node {
                    flex_direction: FlexDirection::Column,
                    min_height: Val::Px(8.0 * 22.0),
                    justify_content: JustifyContent::FlexEnd,
                    ..default()
                },
            ));
            p.spawn((
                TalkKnown,
                Text::new(""),
                font.text_font(14.0),
                TextColor(PLAYER_COLOR),
            ));
            p.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(6.0),
                ..default()
            })
            .with_children(|row| {
                row.spawn((Text::new("話題 >"), font.text_font(18.0)));
                row.spawn((
                    TalkInput,
                    TextInput,
                    EditableText {
                        allow_newlines: false,
                        max_characters: Some(32),
                        ..default()
                    },
                    font.text_font(18.0),
                    Node {
                        flex_grow: 1.0,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.08)),
                ))
                .observe(on_input_key);
            });
        });
}

/// Enter で入力欄の内容を say-keyword として送る。
fn on_input_key(
    ev: On<FocusedInput<KeyboardInput>>,
    mut inputs: Query<&mut EditableText, With<TalkInput>>,
    conv: Res<Conversation>,
    queue: Res<CommandQueue>,
) {
    if ev.input.state != ButtonState::Pressed || ev.input.logical_key != Key::Enter {
        return;
    }
    let Ok(mut editable) = inputs.get_mut(ev.focused_entity) else {
        return;
    };
    // IME の変換確定の Enter は送信しない
    if editable.is_composing() || !conv.is_active() {
        return;
    }
    if conv.closing {
        editable.clear();
        queue.push(ScriptCommand::EndConversation);
        return;
    }
    let text = editable.value().to_string();
    editable.clear();
    if !text.trim().is_empty() {
        queue.push(ScriptCommand::SayKeyword { text });
    }
}

/// Esc で会話を終える。IME で変換中の Esc は変換の取り消しなので無視する。
fn escape_ends_conversation(
    keys: Res<ButtonInput<KeyCode>>,
    conv: Res<Conversation>,
    inputs: Query<&EditableText, With<TalkInput>>,
    queue: Res<CommandQueue>,
) {
    if conv.is_active()
        && keys.just_pressed(KeyCode::Escape)
        && !inputs.iter().any(EditableText::is_composing)
    {
        queue.push(ScriptCommand::EndConversation);
    }
}

/// 会話中は入力欄にフォーカスを置き続ける。
fn keep_input_focus(
    conv: Res<Conversation>,
    mut focus: ResMut<InputFocus>,
    input: Single<Entity, With<TalkInput>>,
) {
    let focused = focus.get() == Some(*input);
    if conv.is_active() && !focused {
        focus.set(*input, FocusCause::Navigated);
    } else if !conv.is_active() && focused {
        focus.clear();
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_talk_ui(
    mut commands: Commands,
    conv: Res<Conversation>,
    known: Res<KnownKeywords>,
    font: Res<GameFont>,
    mut panel: Single<&mut Node, With<TalkPanel>>,
    mut title: Single<&mut Text, (With<TalkTitle>, Without<TalkKnown>)>,
    mut known_text: Single<&mut Text, (With<TalkKnown>, Without<TalkTitle>)>,
    log: Single<Entity, With<TalkLog>>,
) {
    if !conv.is_changed() && !known.is_changed() {
        return;
    }
    let Some((_, name)) = &conv.partner else {
        panel.display = Display::None;
        return;
    };
    panel.display = Display::Flex;
    title.0 = if conv.closing {
        format!("{name}との会話 (Enter か Esc で閉じる)")
    } else {
        format!("{name}と話している (話題を入力して Enter / Esc で終了)")
    };
    known_text.0 = if known.0.is_empty() {
        "覚えた言葉: なし".to_string()
    } else {
        format!("覚えた言葉: {}", known.0.join("、"))
    };

    commands.entity(*log).despawn_children().with_children(|p| {
        for line in &conv.log {
            let (prefix, color) = match &line.speaker {
                Speaker::Npc(n) => (format!("{n}「"), Color::WHITE),
                Speaker::Player => ("あなた「".to_string(), PLAYER_COLOR),
                Speaker::Narration => (String::new(), PLAYER_COLOR),
            };
            let suffix = if prefix.is_empty() { "" } else { "」" };
            p.spawn((Text::new(prefix), font.text_font(18.0), TextColor(color)))
                .with_children(|t| {
                    for seg in &line.segments {
                        let c = if seg.keyword { KEYWORD_COLOR } else { color };
                        t.spawn((
                            TextSpan::new(seg.text.clone()),
                            font.text_font(18.0),
                            TextColor(c),
                        ));
                    }
                    t.spawn((
                        TextSpan::new(suffix),
                        font.text_font(18.0),
                        TextColor(color),
                    ));
                });
        }
    });
}
