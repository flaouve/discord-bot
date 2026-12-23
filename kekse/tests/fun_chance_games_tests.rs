mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ApplicationCommandData, ButtonStyle, CommandOption, CommandOptionValue, Component,
    InstallationContextType, Interaction, InteractionContextType, InteractionData,
    InteractionResponse, InteractionResponseData, InteractionResponseType, InteractionType,
    MessageComponentData, ModalInputValue, ModalSubmitData, ResolvedUser, Router, User,
    DEFAULT_EMBED_COLOR, EPHEMERAL_FLAG,
};
use kekse_bot::fun::chance::{
    detect_turkish, evaluate_roulette_bet, is_red_number, parse_dice_notation, register_chance,
    ChanceService, COIN_UI_PREFIX, DICE_UI_PREFIX, ROULETTE_UI_PREFIX, TRY_UI_PREFIX,
};
use kekse_bot::fun::games::{
    c4_best_column, register_games, ttt_best_move, GamesService, C4_UI_PREFIX, GUESS_MODAL_PREFIX,
    GUESS_UI_PREFIX, RPS_UI_PREFIX, TOD_UI_PREFIX, TTT_UI_PREFIX, WYR_UI_PREFIX,
};
use kekse_bot::store::FunRepo;

const BOT_ID: &str = "900000000000000001";
const P1_ID: &str = "900000000000000011";
const P2_ID: &str = "900000000000000022";
const P3_ID: &str = "900000000000000033";

struct TestEnv {
    client: Arc<FakeClient>,
    router: Arc<Router>,
    fun_repo: Arc<FunRepo>,
}

fn setup_env() -> TestEnv {
    let db = open_memory_db();
    let fun_repo = Arc::new(FunRepo::new(db));
    let client = Arc::new(FakeClient::new(BOT_ID));
    let router = Arc::new(Router::new());

    let chance_svc = Arc::new(ChanceService::new(fun_repo.clone(), DEFAULT_EMBED_COLOR));
    register_chance(&router, chance_svc);

    let games_svc = Arc::new(GamesService::new(fun_repo.clone(), DEFAULT_EMBED_COLOR));
    register_games(&router, games_svc);

    TestEnv {
        client,
        router,
        fun_repo,
    }
}

fn make_user(id: &str, name: &str, bot: bool) -> User {
    User {
        id: id.to_string(),
        username: name.to_string(),
        global_name: name.to_string(),
        bot,
        ..Default::default()
    }
}

fn make_dm_cmd(
    user_id: &str,
    username: &str,
    cmd: &str,
    options: Vec<CommandOption>,
) -> Interaction {
    make_dm_cmd_with_resolved(user_id, username, cmd, options, vec![])
}

fn make_dm_cmd_with_resolved(
    user_id: &str,
    username: &str,
    cmd: &str,
    options: Vec<CommandOption>,
    resolved: Vec<ResolvedUser>,
) -> Interaction {
    let mut resolved_users = std::collections::HashMap::new();
    for u in resolved {
        resolved_users.insert(u.id.clone(), u);
    }
    Interaction {
        id: format!("ix-{cmd}-{user_id}"),
        token: format!("tok-{cmd}-{user_id}"),
        kind: InteractionType::ApplicationCommand,
        guild_id: String::new(),
        channel_id: "dm-chan-1".to_string(),
        member: None,
        user: Some(make_user(user_id, username, false)),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: cmd.to_string(),
            options,
            resolved_users,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn make_dm_component(user_id: &str, username: &str, custom_id: &str) -> Interaction {
    Interaction {
        id: format!("ix-btn-{user_id}"),
        token: format!("tok-btn-{user_id}"),
        kind: InteractionType::MessageComponent,
        guild_id: String::new(),
        channel_id: "dm-chan-1".to_string(),
        member: None,
        user: Some(make_user(user_id, username, false)),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 2,
            values: vec![],
        }),
        ..Default::default()
    }
}

fn make_dm_modal(
    user_id: &str,
    username: &str,
    custom_id: &str,
    field: &str,
    value: &str,
) -> Interaction {
    Interaction {
        id: format!("ix-modal-{user_id}"),
        token: format!("tok-modal-{user_id}"),
        kind: InteractionType::ModalSubmit,
        guild_id: String::new(),
        channel_id: "dm-chan-1".to_string(),
        member: None,
        user: Some(make_user(user_id, username, false)),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components: vec![vec![ModalInputValue {
                custom_id: field.to_string(),
                value: value.to_string(),
            }]],
        }),
        ..Default::default()
    }
}

fn last_resp(client: &FakeClient) -> InteractionResponse {
    client.responses().pop().expect("expected response").resp
}

fn last_data(client: &FakeClient) -> InteractionResponseData {
    last_resp(client).data.expect("expected response data")
}

fn collect_buttons(
    components: &[kekse_bot::bot::ActionRow],
) -> Vec<(String, String, ButtonStyle, bool)> {
    let mut out = Vec::new();
    for row in components {
        for c in &row.components {
            if let Component::Button {
                custom_id,
                label,
                style,
                disabled,
                ..
            } = c
            {
                out.push((custom_id.clone(), label.clone(), *style, *disabled));
            }
        }
    }
    out
}

fn assert_all_custom_ids_within_limit(components: &[kekse_bot::bot::ActionRow]) {
    for row in components {
        assert!(
            row.components.len() <= 5,
            "Discord allows at most 5 components per row"
        );
        for c in &row.components {
            if let Component::Button { custom_id, .. } = c {
                assert!(
                    custom_id.len() <= 100,
                    "custom_id exceeded 100 chars ({}): {custom_id}",
                    custom_id.len()
                );
            }
        }
    }
}

#[test]
fn parse_dice_notation_handles_valid_invalid_and_bounds() {
    let d6 = parse_dice_notation("d6").unwrap();
    assert_eq!((d6.count, d6.sides, d6.modifier), (1, 6, 0));

    let two_d6 = parse_dice_notation("2d6").unwrap();
    assert_eq!((two_d6.count, two_d6.sides, two_d6.modifier), (2, 6, 0));

    let plus = parse_dice_notation("4d10+3").unwrap();
    assert_eq!((plus.count, plus.sides, plus.modifier), (4, 10, 3));

    let minus = parse_dice_notation("3D8 - 2").unwrap();
    assert_eq!((minus.count, minus.sides, minus.modifier), (3, 8, -2));

    let max_ok = parse_dice_notation("25d1000+1000").unwrap();
    assert_eq!(
        (max_ok.count, max_ok.sides, max_ok.modifier),
        (25, 1000, 1000)
    );

    assert!(parse_dice_notation("0d6").is_err());
    assert!(parse_dice_notation("26d6").is_err());
    assert!(parse_dice_notation("2d1").is_err());
    assert!(parse_dice_notation("2d1001").is_err());
    assert!(parse_dice_notation("2d6+1001").is_err());
    assert!(parse_dice_notation("2d6-1001").is_err());
    assert!(parse_dice_notation("abc").is_err());
    assert!(parse_dice_notation("").is_err());
}

#[test]
fn detect_turkish_distinguishes_en_and_tr() {
    assert!(detect_turkish("Bugün hava nasıl?"));
    assert!(detect_turkish("Beni seviyor mu?"));
    assert!(detect_turkish("Bu proje basarili olur mu"));
    assert!(detect_turkish("Yarın şansım iyi olacak mı?"));
    assert!(detect_turkish("Iğdır çok güzel"));
    assert!(!detect_turkish("Will I win the lottery tomorrow?"));
    assert!(!detect_turkish("Should I eat pizza tonight?"));
    assert!(!detect_turkish("Is Rust awesome?"));
}

#[test]
fn roulette_red_numbers_and_bet_evaluation_are_accurate() {
    let expected_red = [
        1u8, 3, 5, 7, 9, 12, 14, 16, 18, 19, 21, 23, 25, 27, 30, 32, 34, 36,
    ];
    for n in 0..=36u8 {
        assert_eq!(
            is_red_number(n),
            expected_red.contains(&n),
            "mismatch for roulette number {n}"
        );
    }

    // 0 is green ONLY (not red, black, even, or odd)
    assert!(evaluate_roulette_bet("green", 0));
    assert!(!evaluate_roulette_bet("red", 0));
    assert!(!evaluate_roulette_bet("black", 0));
    assert!(!evaluate_roulette_bet("even", 0));
    assert!(!evaluate_roulette_bet("odd", 0));

    // Standard checks
    assert!(evaluate_roulette_bet("red", 1));
    assert!(!evaluate_roulette_bet("black", 1));
    assert!(evaluate_roulette_bet("black", 2));
    assert!(evaluate_roulette_bet("even", 2));
    assert!(!evaluate_roulette_bet("odd", 2));
    assert!(evaluate_roulette_bet("odd", 3));
    assert!(!evaluate_roulette_bet("green", 18));
    assert!(!evaluate_roulette_bet("invalid", 1));
}

#[tokio::test]
async fn all_11_commands_registered_with_multi_context_and_user_install() {
    let env = setup_env();
    let cmds = env.router.commands();
    let expected = [
        "coin",
        "dice",
        "try",
        "8ball",
        "roulette",
        "rps",
        "tictactoe",
        "connect4",
        "truthordare",
        "wouldyourather",
        "guess",
    ];
    assert_eq!(cmds.len(), expected.len());
    for name in expected {
        let def = cmds
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("missing command /{name}"));
        let ctx = def.contexts.as_ref().expect("contexts must be set");
        assert!(ctx.contains(&InteractionContextType::Guild));
        assert!(ctx.contains(&InteractionContextType::BotDm));
        assert!(ctx.contains(&InteractionContextType::PrivateChannel));
        let installs = def
            .integration_types
            .as_ref()
            .expect("integration_types must be set");
        assert!(installs.contains(&InstallationContextType::Guild));
        assert!(installs.contains(&InstallationContextType::User));
    }
}

#[tokio::test]
async fn all_chance_commands_work_in_group_dm_and_persist_roulette() {
    let env = setup_env();

    // /coin
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "coin",
                vec![CommandOption {
                    name: "call".to_string(),
                    value: CommandOptionValue::String("heads".to_string()),
                }],
            ),
        )
        .await;
    let coin_resp = last_data(&env.client);
    assert!(!coin_resp.embeds.is_empty());
    assert_all_custom_ids_within_limit(&coin_resp.components);
    let coin_btns = collect_buttons(&coin_resp.components);
    assert!(coin_btns
        .iter()
        .any(|(id, _, _, _)| id.starts_with(COIN_UI_PREFIX)));
    // Trigger Flip Again button in Group DM
    let flip_id = coin_btns
        .iter()
        .find(|(_, label, _, _)| label.contains("Flip Again"))
        .unwrap()
        .0
        .clone();
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &flip_id),
        )
        .await;
    assert_eq!(
        last_resp(&env.client).kind,
        InteractionResponseType::UpdateMessage
    );

    // /dice
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "dice",
                vec![CommandOption {
                    name: "notation".to_string(),
                    value: CommandOptionValue::String("3d6+2".to_string()),
                }],
            ),
        )
        .await;
    let dice_resp = last_data(&env.client);
    assert!(!dice_resp.embeds.is_empty());
    assert_all_custom_ids_within_limit(&dice_resp.components);
    let dice_btns = collect_buttons(&dice_resp.components);
    let roll_again_id = dice_btns
        .iter()
        .find(|(id, label, _, _)| id.starts_with(DICE_UI_PREFIX) && label.contains("Roll Again"))
        .unwrap()
        .0
        .clone();
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &roll_again_id),
        )
        .await;
    assert_eq!(
        last_resp(&env.client).kind,
        InteractionResponseType::UpdateMessage
    );

    // /try with 200-char action text -> custom_id stays <= 100 chars
    let long_action = "a".repeat(200);
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "try",
                vec![
                    CommandOption {
                        name: "action".to_string(),
                        value: CommandOptionValue::String(long_action.clone()),
                    },
                    CommandOption {
                        name: "chance".to_string(),
                        value: CommandOptionValue::Integer(65),
                    },
                ],
            ),
        )
        .await;
    let try_resp = last_data(&env.client);
    assert!(!try_resp.embeds.is_empty());
    assert!(try_resp.embeds[0].description.contains(&long_action));
    assert_all_custom_ids_within_limit(&try_resp.components);
    let try_again_id = collect_buttons(&try_resp.components)
        .into_iter()
        .find(|(id, label, _, _)| id.starts_with(TRY_UI_PREFIX) && label.contains("Try Again"))
        .unwrap()
        .0;
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &try_again_id),
        )
        .await;
    assert_eq!(
        last_resp(&env.client).kind,
        InteractionResponseType::UpdateMessage
    );

    // /8ball
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "8ball",
                vec![CommandOption {
                    name: "question".to_string(),
                    value: CommandOptionValue::String("Bugün şanslı mıyım?".to_string()),
                }],
            ),
        )
        .await;
    let ball_resp = last_data(&env.client);
    assert!(!ball_resp.embeds.is_empty());
    assert!(ball_resp.embeds[0].description.contains("Bugün"));

    // /roulette persists points in FunRepo
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "roulette",
                vec![
                    CommandOption {
                        name: "bet".to_string(),
                        value: CommandOptionValue::String("red".to_string()),
                    },
                    CommandOption {
                        name: "wager".to_string(),
                        value: CommandOptionValue::Integer(25),
                    },
                ],
            ),
        )
        .await;
    let roul_resp = last_data(&env.client);
    assert!(!roul_resp.embeds.is_empty());
    assert_all_custom_ids_within_limit(&roul_resp.components);
    let roul_btns = collect_buttons(&roul_resp.components);
    assert!(roul_btns.iter().any(
        |(id, label, _, _)| id.starts_with(ROULETTE_UI_PREFIX) && label.contains("Spin Again")
    ));

    let stats = env
        .fun_repo
        .get_game_stats(P1_ID, "roulette")
        .await
        .unwrap();
    assert_eq!(stats.wins + stats.losses, 1);
    assert!(stats.points == 125 || stats.points == 75);

    // Reject wager > balance
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "roulette",
                vec![
                    CommandOption {
                        name: "bet".to_string(),
                        value: CommandOptionValue::String("black".to_string()),
                    },
                    CommandOption {
                        name: "wager".to_string(),
                        value: CommandOptionValue::Integer(500),
                    },
                ],
            ),
        )
        .await;
    let rejected = last_data(&env.client);
    assert_ne!(rejected.flags & EPHEMERAL_FLAG, 0);

    // Never uses channel_message_send*
    assert!(env.client.messages().is_empty());
    assert!(env.client.embeds().is_empty());
    assert!(env.client.complex_messages().is_empty());
}

#[test]
fn ttt_best_move_takes_win_and_blocks_opponent() {
    // AI (1) has two in top row -> must take index 2
    let win_board = [
        Some(1),
        Some(1),
        None,
        Some(0),
        Some(0),
        None,
        None,
        None,
        None,
    ];
    assert_eq!(ttt_best_move(&win_board, 1), Some(2));

    // Opponent (0) threatens diagonal 0-4-8 -> AI (1) must block at index 8
    let block_board = [
        Some(0),
        None,
        Some(1),
        None,
        Some(0),
        None,
        None,
        None,
        None,
    ];
    assert_eq!(ttt_best_move(&block_board, 1), Some(8));
}

#[tokio::test]
async fn tictactoe_2p_enforces_turns_and_highlights_win_green() {
    let env = setup_env();
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd_with_resolved(
                P1_ID,
                "Alice",
                "tictactoe",
                vec![CommandOption {
                    name: "opponent".to_string(),
                    value: CommandOptionValue::User(P2_ID.to_string()),
                }],
                vec![ResolvedUser {
                    id: P2_ID.to_string(),
                    username: "Bob".to_string(),
                    global_name: "Bob".to_string(),
                    bot: false,
                    ..Default::default()
                }],
            ),
        )
        .await;

    let start = last_data(&env.client);
    assert_all_custom_ids_within_limit(&start.components);
    let btns = collect_buttons(&start.components);
    let cell_prefix = btns[0].0.split(':').take(2).collect::<Vec<_>>().join(":");
    assert!(btns[0].0.starts_with(TTT_UI_PREFIX));

    // P2 tries to play out of turn -> ephemeral rejection
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P2_ID, "Bob", &format!("{cell_prefix}:0")),
        )
        .await;
    let out_of_turn = last_data(&env.client);
    assert_ne!(out_of_turn.flags & EPHEMERAL_FLAG, 0);

    // P1 wins across top row: 0, 1, 2; P2 plays 3, 4
    let moves = [
        (P1_ID, "Alice", 0),
        (P2_ID, "Bob", 3),
        (P1_ID, "Alice", 1),
        (P2_ID, "Bob", 4),
        (P1_ID, "Alice", 2),
    ];
    for (uid, name, idx) in moves {
        env.router
            .handle_interaction(
                env.client.clone(),
                make_dm_component(uid, name, &format!("{cell_prefix}:{idx}")),
            )
            .await;
    }

    let final_resp = last_resp(&env.client);
    assert_eq!(final_resp.kind, InteractionResponseType::UpdateMessage);
    let final_data = final_resp.data.unwrap();
    let final_btns = collect_buttons(&final_data.components);
    for idx in [0usize, 1, 2] {
        let btn = final_btns
            .iter()
            .find(|(id, _, _, _)| id.ends_with(&format!(":{idx}")))
            .unwrap();
        assert_eq!(
            btn.2,
            ButtonStyle::Success,
            "winning cell {idx} should be green"
        );
    }

    let p1_stats = env
        .fun_repo
        .get_game_stats(P1_ID, "tictactoe")
        .await
        .unwrap();
    let p2_stats = env
        .fun_repo
        .get_game_stats(P2_ID, "tictactoe")
        .await
        .unwrap();
    assert_eq!(p1_stats.wins, 1);
    assert_eq!(p2_stats.losses, 1);
}

#[test]
fn c4_best_column_takes_win_and_blocks_diagonal_threat() {
    // AI (2) has 3 horizontal at bottom rows cols 0,1,2 -> must play col 3
    let mut win_board = [[0u8; 7]; 6];
    win_board[5][0] = 2;
    win_board[5][1] = 2;
    win_board[5][2] = 2;
    assert_eq!(c4_best_column(&win_board, 2), Some(3));

    // Opponent (1) has 3 in a diagonal going up-right: (5,0), (4,1), (3,2); support under (2,3) ready
    let mut block_board = [[0u8; 7]; 6];
    block_board[5][0] = 1;
    block_board[4][1] = 1;
    block_board[3][2] = 1;
    block_board[5][3] = 2;
    block_board[4][3] = 1;
    block_board[3][3] = 2;
    assert_eq!(c4_best_column(&block_board, 2), Some(3));
}

#[tokio::test]
async fn connect4_full_column_disabled_and_diagonal_win_detected() {
    let env = setup_env();
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd_with_resolved(
                P1_ID,
                "Alice",
                "connect4",
                vec![CommandOption {
                    name: "opponent".to_string(),
                    value: CommandOptionValue::User(P2_ID.to_string()),
                }],
                vec![ResolvedUser {
                    id: P2_ID.to_string(),
                    username: "Bob".to_string(),
                    global_name: "Bob".to_string(),
                    bot: false,
                    ..Default::default()
                }],
            ),
        )
        .await;

    let start = last_data(&env.client);
    assert_all_custom_ids_within_limit(&start.components);
    let btns = collect_buttons(&start.components);
    assert_eq!(
        start.components.len(),
        2,
        "Connect 4 should use 2 button rows"
    );
    let prefix = btns[0].0.split(':').take(2).collect::<Vec<_>>().join(":");
    assert!(btns[0].0.starts_with(C4_UI_PREFIX));

    // Fill column 0 (6 drops alternating) and verify column 0 button becomes disabled
    let fill_seq = [P1_ID, P2_ID, P1_ID, P2_ID, P1_ID, P2_ID];
    for (i, uid) in fill_seq.iter().enumerate() {
        let name = if i % 2 == 0 { "Alice" } else { "Bob" };
        env.router
            .handle_interaction(
                env.client.clone(),
                make_dm_component(uid, name, &format!("{prefix}:0")),
            )
            .await;
    }
    let after_fill = last_data(&env.client);
    let col0_btn = collect_buttons(&after_fill.components)
        .into_iter()
        .find(|(id, _, _, _)| id.ends_with(":0"))
        .unwrap();
    assert!(col0_btn.3, "full column 0 must be disabled");

    // Start a fresh 2p game for diagonal 4-in-a-row win:
    // P1 gets (5,1), (4,2), (3,3), (2,4)
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd_with_resolved(
                P1_ID,
                "Alice",
                "connect4",
                vec![CommandOption {
                    name: "opponent".to_string(),
                    value: CommandOptionValue::User(P2_ID.to_string()),
                }],
                vec![ResolvedUser {
                    id: P2_ID.to_string(),
                    username: "Bob".to_string(),
                    global_name: "Bob".to_string(),
                    bot: false,
                    ..Default::default()
                }],
            ),
        )
        .await;
    let g2 = last_data(&env.client);
    let p2_prefix = collect_buttons(&g2.components)[0]
        .0
        .split(':')
        .take(2)
        .collect::<Vec<_>>()
        .join(":");

    let diag_moves = [
        (P1_ID, 1), // (5,1) P1
        (P2_ID, 2), // (5,2) P2
        (P1_ID, 2), // (4,2) P1
        (P2_ID, 3), // (5,3) P2
        (P1_ID, 3), // (4,3) P1
        (P2_ID, 4), // (5,4) P2
        (P1_ID, 3), // (3,3) P1
        (P2_ID, 4), // (4,4) P2
        (P1_ID, 4), // (3,4) P1
        (P2_ID, 6), // filler (5,6) P2
        (P1_ID, 4), // (2,4) P1 -> diagonal win!
    ];
    for (uid, col) in diag_moves {
        let name = if uid == P1_ID { "Alice" } else { "Bob" };
        env.router
            .handle_interaction(
                env.client.clone(),
                make_dm_component(uid, name, &format!("{p2_prefix}:{col}")),
            )
            .await;
    }

    let p1_c4 = env
        .fun_repo
        .get_game_stats(P1_ID, "connect4")
        .await
        .unwrap();
    let p2_c4 = env
        .fun_repo
        .get_game_stats(P2_ID, "connect4")
        .await
        .unwrap();
    assert_eq!(p1_c4.wins, 1);
    assert_eq!(p2_c4.losses, 1);
}

#[tokio::test]
async fn rps_2p_hides_first_pick_until_both_lock_in() {
    let env = setup_env();
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd_with_resolved(
                P1_ID,
                "Alice",
                "rps",
                vec![CommandOption {
                    name: "opponent".to_string(),
                    value: CommandOptionValue::User(P2_ID.to_string()),
                }],
                vec![ResolvedUser {
                    id: P2_ID.to_string(),
                    username: "Bob".to_string(),
                    global_name: "Bob".to_string(),
                    bot: false,
                    ..Default::default()
                }],
            ),
        )
        .await;

    let start = last_data(&env.client);
    assert_all_custom_ids_within_limit(&start.components);
    let prefix = collect_buttons(&start.components)[0]
        .0
        .split(':')
        .take(2)
        .collect::<Vec<_>>()
        .join(":");
    assert!(prefix.starts_with(RPS_UI_PREFIX));

    // P1 locks in Rock
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{prefix}:rock")),
        )
        .await;
    let after_p1 = last_data(&env.client);
    let public_desc = &after_p1.embeds[0].description;
    assert!(
        !public_desc.contains("Rock")
            && !public_desc.contains("Paper")
            && !public_desc.contains("Scissors")
            && !public_desc.contains("🪨"),
        "public description must NOT leak P1's pick before P2 locks in: {public_desc}"
    );
    assert!(public_desc.contains("Locked"));

    // P1 got an ephemeral followup confirming their pick
    let fu = env.client.complex_followups().last().unwrap().data.clone();
    assert_ne!(fu.flags & EPHEMERAL_FLAG, 0);
    assert!(fu.content.contains("Rock"));

    // P2 locks in Scissors -> reveal both & Alice wins
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P2_ID, "Bob", &format!("{prefix}:scissors")),
        )
        .await;
    let after_p2 = last_data(&env.client);
    let reveal_text = after_p2.embeds[0].description.clone();
    assert!(reveal_text.contains("Rock") && reveal_text.contains("Scissors"));
    assert!(reveal_text.contains("Alice"));

    let p1_stats = env.fun_repo.get_game_stats(P1_ID, "rps").await.unwrap();
    let p2_stats = env.fun_repo.get_game_stats(P2_ID, "rps").await.unwrap();
    assert_eq!(p1_stats.wins, 1);
    assert_eq!(p2_stats.losses, 1);
}

#[tokio::test]
async fn truth_or_dare_transitions_across_all_buttons() {
    let env = setup_env();
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(P1_ID, "Alice", "truthordare", vec![]),
        )
        .await;
    let start = last_data(&env.client);
    assert_all_custom_ids_within_limit(&start.components);
    let btns = collect_buttons(&start.components);
    let prefix = btns[0].0.split(':').take(2).collect::<Vec<_>>().join(":");
    assert!(prefix.starts_with(TOD_UI_PREFIX));

    for action in ["truth", "dare", "random", "pass"] {
        env.router
            .handle_interaction(
                env.client.clone(),
                make_dm_component(P1_ID, "Alice", &format!("{prefix}:{action}")),
            )
            .await;
        let resp = last_resp(&env.client);
        assert_eq!(resp.kind, InteractionResponseType::UpdateMessage);
        let data = resp.data.unwrap();
        assert!(!data.embeds.is_empty());
        assert_all_custom_ids_within_limit(&data.components);
    }
}

#[tokio::test]
async fn would_you_rather_updates_live_percentages_and_switches_vote_without_double_count() {
    let env = setup_env();
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(P1_ID, "Alice", "wouldyourather", vec![]),
        )
        .await;
    let start = last_data(&env.client);
    assert_all_custom_ids_within_limit(&start.components);
    let prefix = collect_buttons(&start.components)[0]
        .0
        .split(':')
        .take(2)
        .collect::<Vec<_>>()
        .join(":");
    assert!(prefix.starts_with(WYR_UI_PREFIX));

    // P1 votes A -> 1 vs 0 (100% / 0%)
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{prefix}:a")),
        )
        .await;
    let v1 = last_data(&env.client);
    assert!(v1.embeds[0].description.contains("100%"));
    assert!(v1.embeds[0].description.contains("1 vote"));

    // P2 votes B -> 1 vs 1 (50% / 50%)
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P2_ID, "Bob", &format!("{prefix}:b")),
        )
        .await;
    let v2 = last_data(&env.client);
    assert!(v2.embeds[0].description.contains("50%"));

    // P1 switches vote to B -> 0 vs 2 (0% / 100%) — NO double counting!
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{prefix}:b")),
        )
        .await;
    let v3 = last_data(&env.client);
    let desc = &v3.embeds[0].description;
    assert!(desc.contains("2 votes") || desc.contains("2"));
    assert!(desc.contains("0%"));
    assert!(desc.contains("100%"));

    // P3 hits New Question -> resets votes
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P3_ID, "Charlie", &format!("{prefix}:new")),
        )
        .await;
    let v_new = last_data(&env.client);
    assert!(!v_new.embeds[0].description.contains("2 votes"));
}

#[tokio::test]
async fn guess_modal_narrows_range_and_detects_win() {
    let env = setup_env();
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "guess",
                vec![CommandOption {
                    name: "max".to_string(),
                    value: CommandOptionValue::Integer(10),
                }],
            ),
        )
        .await;
    let start = last_data(&env.client);
    assert_all_custom_ids_within_limit(&start.components);
    let btns = collect_buttons(&start.components);
    let guess_btn_id = btns
        .iter()
        .find(|(id, label, _, _)| id.starts_with(GUESS_UI_PREFIX) && label.contains("Guess"))
        .unwrap()
        .0
        .clone();
    let game_id = guess_btn_id.split(':').nth(1).unwrap().to_string();

    // Clicking "Make a Guess" opens a modal with custom_id fun_guess_modal:{game_id}
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &guess_btn_id),
        )
        .await;
    let modal_resp = last_resp(&env.client);
    assert_eq!(modal_resp.kind, InteractionResponseType::Modal);
    let modal_data = modal_resp.data.unwrap();
    let modal_cid = modal_data.custom_id.clone();
    assert_eq!(modal_cid, format!("{GUESS_MODAL_PREFIX}{game_id}"));
    assert!(modal_cid.len() <= 100);

    // Binary-search by submitting guesses until won (range 1..=10 finishes in <= 4 steps)
    let mut low = 1i64;
    let mut high = 10i64;
    let mut won = false;
    let mut saw_narrow = false;
    for _ in 0..10 {
        let mid = (low + high) / 2;
        env.router
            .handle_interaction(
                env.client.clone(),
                make_dm_modal(P1_ID, "Alice", &modal_cid, "number", &mid.to_string()),
            )
            .await;
        let resp = last_resp(&env.client);
        let data = resp.data.unwrap();
        let desc = data.embeds[0].description.clone();
        if desc.contains("Higher") {
            saw_narrow = true;
            low = mid + 1;
        } else if desc.contains("Lower") {
            saw_narrow = true;
            high = mid - 1;
        } else if desc.contains("guessed it") || desc.contains("You Win") || desc.contains("wins") {
            won = true;
            break;
        }
    }
    assert!(won, "binary search over 1..=10 must win");
    let _ = saw_narrow;
    let stats = env.fun_repo.get_game_stats(P1_ID, "guess").await.unwrap();
    assert_eq!(stats.wins, 1);
}

#[test]
fn parse_dice_notation_rejects_leading_plus_and_bounds_error_echo() {
    assert!(parse_dice_notation("+2d6").is_err());
    assert!(parse_dice_notation("2d+6").is_err());
    let long_bad = "x".repeat(500);
    let err = parse_dice_notation(&long_bad).unwrap_err();
    assert!(
        err.chars().count() < 150,
        "error message should truncate raw input, got len {}: {err}",
        err.chars().count()
    );
}

#[tokio::test]
async fn try_and_8ball_truncate_6000_char_inputs() {
    let env = setup_env();
    let huge = "z".repeat(6000);

    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "try",
                vec![CommandOption {
                    name: "action".to_string(),
                    value: CommandOptionValue::String(huge.clone()),
                }],
            ),
        )
        .await;
    let try_data = last_data(&env.client);
    let try_desc_len = try_data.embeds[0].description.chars().count();
    assert!(
        try_desc_len <= 700,
        "/try embed description must be truncated well within Discord limits, got {try_desc_len}"
    );
    assert!(try_data.embeds[0].description.contains("..."));

    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "8ball",
                vec![CommandOption {
                    name: "question".to_string(),
                    value: CommandOptionValue::String(huge),
                }],
            ),
        )
        .await;
    let ball_data = last_data(&env.client);
    let ball_desc_len = ball_data.embeds[0].description.chars().count();
    assert!(
        ball_desc_len <= 700,
        "/8ball embed description must be truncated well within Discord limits, got {ball_desc_len}"
    );
    assert!(ball_data.embeds[0].description.contains("..."));
}

#[tokio::test]
async fn roulette_green_14x_payout_and_stimulus_rescue() {
    let env = setup_env();

    // Direct /roulette green wager=10 -> either +130 (total 230, 14x return) or -10 (total 90)
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd(
                P1_ID,
                "Alice",
                "roulette",
                vec![
                    CommandOption {
                        name: "bet".to_string(),
                        value: CommandOptionValue::String("green".to_string()),
                    },
                    CommandOption {
                        name: "wager".to_string(),
                        value: CommandOptionValue::Integer(10),
                    },
                ],
            ),
        )
        .await;
    let p1_stats = env
        .fun_repo
        .get_game_stats(P1_ID, "roulette")
        .await
        .unwrap();
    assert!(
        p1_stats.points == 230 || p1_stats.points == 90,
        "unexpected green roulette balance: {}",
        p1_stats.points
    );

    // Deterministic green payout (+13 * wager) and stimulus rescue when balance hits 0
    let wager = 25i64;
    let win_upd = env
        .fun_repo
        .update_roulette_result(P2_ID, wager * 13, true)
        .await
        .unwrap();
    assert_eq!(win_upd.stats.points, 100 + wager * 13);
    assert!(!win_upd.stimulus_granted);

    let bankrupt_upd = env
        .fun_repo
        .update_roulette_result(P3_ID, -100, false)
        .await
        .unwrap();
    assert!(bankrupt_upd.stimulus_granted);
    assert_eq!(bankrupt_upd.stats.points, 50);
}

#[tokio::test]
async fn guess_validation_turn_enforcement_non_participant_and_midgame_again() {
    let env = setup_env();
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd_with_resolved(
                P1_ID,
                "Alice",
                "guess",
                vec![
                    CommandOption {
                        name: "opponent".to_string(),
                        value: CommandOptionValue::User(P2_ID.to_string()),
                    },
                    CommandOption {
                        name: "max".to_string(),
                        value: CommandOptionValue::Integer(10),
                    },
                ],
                vec![ResolvedUser {
                    id: P2_ID.to_string(),
                    username: "Bob".to_string(),
                    global_name: "Bob".to_string(),
                    bot: false,
                    ..Default::default()
                }],
            ),
        )
        .await;
    let start = last_data(&env.client);
    let open_id = collect_buttons(&start.components)
        .into_iter()
        .find(|(id, label, _, _)| id.starts_with(GUESS_UI_PREFIX) && label.contains("Guess"))
        .unwrap()
        .0;
    let game_id = open_id.split(':').nth(1).unwrap().to_string();
    let modal_cid = format!("{GUESS_MODAL_PREFIX}{game_id}");

    // Non-participant rejected on open and modal
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P3_ID, "Charlie", &open_id),
        )
        .await;
    assert_ne!(last_data(&env.client).flags & EPHEMERAL_FLAG, 0);
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_modal(P3_ID, "Charlie", &modal_cid, "number", "5"),
        )
        .await;
    assert_ne!(last_data(&env.client).flags & EPHEMERAL_FLAG, 0);

    // Wrong player's turn (P2) rejected on open and modal
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P2_ID, "Bob", &open_id),
        )
        .await;
    assert_ne!(last_data(&env.client).flags & EPHEMERAL_FLAG, 0);
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_modal(P2_ID, "Bob", &modal_cid, "number", "5"),
        )
        .await;
    assert_ne!(last_data(&env.client).flags & EPHEMERAL_FLAG, 0);

    // Mid-game crafted `again` rejected
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{GUESS_UI_PREFIX}{game_id}:again")),
        )
        .await;
    let mid_again = last_data(&env.client);
    assert_ne!(mid_again.flags & EPHEMERAL_FLAG, 0);
    assert!(mid_again.content.contains("still in progress"));

    // Non-numeric & out-of-range guesses rejected ephemerally
    for bad in ["abc", "0", "11"] {
        env.router
            .handle_interaction(
                env.client.clone(),
                make_dm_modal(P1_ID, "Alice", &modal_cid, "number", bad),
            )
            .await;
        assert_ne!(
            last_data(&env.client).flags & EPHEMERAL_FLAG,
            0,
            "expected ephemeral error for guess '{bad}'"
        );
    }
}

#[tokio::test]
async fn rps_ttt_c4_reject_midgame_again_and_post_finish_moves() {
    let env = setup_env();

    // --- RPS ---
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd_with_resolved(
                P1_ID,
                "Alice",
                "rps",
                vec![CommandOption {
                    name: "opponent".to_string(),
                    value: CommandOptionValue::User(P2_ID.to_string()),
                }],
                vec![ResolvedUser {
                    id: P2_ID.to_string(),
                    username: "Bob".to_string(),
                    global_name: "Bob".to_string(),
                    bot: false,
                    ..Default::default()
                }],
            ),
        )
        .await;
    let rps_start = last_data(&env.client);
    let rps_prefix = collect_buttons(&rps_start.components)[0]
        .0
        .split(':')
        .take(2)
        .collect::<Vec<_>>()
        .join(":");

    // P1 locks in, then P2 tries crafted `again` mid-game -> rejected, P1 stays locked
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{rps_prefix}:rock")),
        )
        .await;
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P2_ID, "Bob", &format!("{rps_prefix}:again")),
        )
        .await;
    let rps_mid = last_data(&env.client);
    assert_ne!(rps_mid.flags & EPHEMERAL_FLAG, 0);
    assert!(rps_mid.content.contains("still in progress"));

    // P2 finishes match -> extra move rejected
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P2_ID, "Bob", &format!("{rps_prefix}:paper")),
        )
        .await;
    let rps_end = last_data(&env.client);
    assert!(rps_end.embeds[0].description.contains("Bob wins"));
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{rps_prefix}:scissors")),
        )
        .await;
    assert_ne!(last_data(&env.client).flags & EPHEMERAL_FLAG, 0);

    // --- Tic-Tac-Toe ---
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd_with_resolved(
                P1_ID,
                "Alice",
                "tictactoe",
                vec![CommandOption {
                    name: "opponent".to_string(),
                    value: CommandOptionValue::User(P2_ID.to_string()),
                }],
                vec![ResolvedUser {
                    id: P2_ID.to_string(),
                    username: "Bob".to_string(),
                    global_name: "Bob".to_string(),
                    bot: false,
                    ..Default::default()
                }],
            ),
        )
        .await;
    let ttt_start = last_data(&env.client);
    let ttt_prefix = collect_buttons(&ttt_start.components)[0]
        .0
        .split(':')
        .take(2)
        .collect::<Vec<_>>()
        .join(":");

    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{ttt_prefix}:0")),
        )
        .await;
    // Crafted mid-game again -> rejected
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{ttt_prefix}:again")),
        )
        .await;
    let ttt_mid = last_data(&env.client);
    assert_ne!(ttt_mid.flags & EPHEMERAL_FLAG, 0);
    assert!(ttt_mid.content.contains("still in progress"));

    // Resign -> extra move rejected
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{ttt_prefix}:resign")),
        )
        .await;
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P2_ID, "Bob", &format!("{ttt_prefix}:1")),
        )
        .await;
    assert_ne!(last_data(&env.client).flags & EPHEMERAL_FLAG, 0);

    // --- Connect 4 ---
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_cmd_with_resolved(
                P1_ID,
                "Alice",
                "connect4",
                vec![CommandOption {
                    name: "opponent".to_string(),
                    value: CommandOptionValue::User(P2_ID.to_string()),
                }],
                vec![ResolvedUser {
                    id: P2_ID.to_string(),
                    username: "Bob".to_string(),
                    global_name: "Bob".to_string(),
                    bot: false,
                    ..Default::default()
                }],
            ),
        )
        .await;
    let c4_start = last_data(&env.client);
    let c4_prefix = collect_buttons(&c4_start.components)[0]
        .0
        .split(':')
        .take(2)
        .collect::<Vec<_>>()
        .join(":");

    // Invalid column >= 7
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{c4_prefix}:9")),
        )
        .await;
    let bad_col = last_data(&env.client);
    assert_ne!(bad_col.flags & EPHEMERAL_FLAG, 0);
    assert!(bad_col.content.contains("Invalid column"));

    // Crafted mid-game again -> rejected
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{c4_prefix}:again")),
        )
        .await;
    let c4_mid = last_data(&env.client);
    assert_ne!(c4_mid.flags & EPHEMERAL_FLAG, 0);
    assert!(c4_mid.content.contains("still in progress"));

    // Resign -> extra move rejected
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P1_ID, "Alice", &format!("{c4_prefix}:resign")),
        )
        .await;
    env.router
        .handle_interaction(
            env.client.clone(),
            make_dm_component(P2_ID, "Bob", &format!("{c4_prefix}:0")),
        )
        .await;
    assert_ne!(last_data(&env.client).flags & EPHEMERAL_FLAG, 0);
}
