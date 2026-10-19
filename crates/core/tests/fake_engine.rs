//! End-to-end test of the process pipeline using a fake engine.
//!
//! The fake engine is a small `sh` script, so the test needs no Rapfi binary.

use std::io::Write;
use std::process::Command;
use std::time::Duration;

use gomocalc_core::{
    analyze_blocking, Coord, CoordMode, Engine, Game, Rule, SearchOptions,
};

const SCRIPT: &str = r#"
echo 'MESSAGE Load config from fake.toml'
while IFS= read -r line; do
    case "$line" in
        ABOUT*)
            echo 'name="FakeRapfi", version="0.0"'
            ;;
        START*|INFO*|YXBOARD*)
            ;;
        YXNBEST*)
            echo 'INFO PV 0'
            echo 'INFO NUMPV 2'
            echo 'INFO DEPTH 12'
            echo 'INFO SELDEPTH 15'
            echo 'INFO NODES 4242'
            echo 'INFO TOTALNODES 9999'
            echo 'INFO TOTALTIME 123'
            echo 'INFO SPEED 81000'
            echo 'INFO EVAL +M3'
            echo 'INFO WINRATE 0.99'
            echo "INFO BESTLINE ${FAKE_MOVE:-7,7} 8,8 9,9"
            echo 'INFO PV DONE'
            echo 'INFO PV 1'
            echo 'INFO DEPTH 10'
            echo 'INFO EVAL 42'
            echo 'INFO WINRATE 0.55'
            echo "INFO BESTLINE 6,6"
            echo 'INFO PV DONE'
            echo 'MESSAGE REALTIME BEST 7,7'
            echo "${FAKE_MOVE:-7,7}"
            ;;
        YXSTOP*)
            echo "${FAKE_MOVE:-7,7}"
            ;;
    esac
done
"#;

fn fake_engine(move_xy: &str) -> Engine {
    let path = std::env::temp_dir().join(format!(
        "gomocalc-fake-{}-{}.sh",
        std::process::id(),
        move_xy.replace(',', "_")
    ));
    let mut file = std::fs::File::create(&path).expect("create fake engine");
    file.write_all(SCRIPT.as_bytes()).expect("write fake engine");
    drop(file);

    let mut cmd = Command::new("sh");
    cmd.arg(&path).env("FAKE_MOVE", move_xy);
    Engine::spawn(cmd, CoordMode::XFlipY, 15).expect("spawn fake engine")
}

fn position() -> Game {
    let mut game = Game::new(15, Rule::Freestyle).unwrap();
    game.set_moves(&[
        Coord::from_notation("H8", 15).unwrap(),
        Coord::from_notation("I9", 15).unwrap(),
    ])
    .unwrap();
    game
}

#[test]
fn full_session_with_fake_engine() {
    let mut engine = fake_engine("7,7");
    let about = engine.handshake(Duration::from_secs(5)).unwrap();
    assert!(about.contains("FakeRapfi"), "about = {about}");

    engine
        .configure(&SearchOptions::default())
        .expect("configure");

    let opts = SearchOptions {
        time_ms: 100,
        multipv: 2,
        ..Default::default()
    };
    let result = analyze_blocking(
        &mut engine,
        &position(),
        &opts,
        Duration::from_secs(2),
    )
    .expect("analysis");

    assert_eq!(result.best, Some(Coord::new(7, 7)));
    assert_eq!(result.depth, Some(12));
    assert_eq!(result.nodes, 9999);
    assert_eq!(result.num_pv, 2);
    assert_eq!(result.eval.as_ref().unwrap().mate_plies(), Some(3));
    assert_eq!(result.pv.len(), 3);
    assert_eq!(result.pv[0], Coord::new(7, 7));
}

#[test]
fn coord_mode_none_flips_y() {
    // Protocol (0,0) -> external (0,14) under coord_conversion_mode = "none".
    let path = std::env::temp_dir().join(format!(
        "gomocalc-fake-none-{}.sh",
        std::process::id()
    ));
    let mut file = std::fs::File::create(&path).expect("create fake engine");
    file.write_all(SCRIPT.as_bytes()).expect("write fake engine");
    drop(file);

    let mut cmd = Command::new("sh");
    cmd.arg(&path).env("FAKE_MOVE", "0,0");
    let mut engine = Engine::spawn(cmd, CoordMode::None, 15).expect("spawn fake engine");
    engine.handshake(Duration::from_secs(5)).unwrap();
    engine.configure(&SearchOptions::default()).unwrap();

    let opts = SearchOptions {
        time_ms: 100,
        ..Default::default()
    };
    let result = analyze_blocking(&mut engine, &position(), &opts, Duration::from_secs(2))
        .expect("analysis");
    assert_eq!(result.best, Some(Coord::new(0, 14)));
    assert_eq!(result.pv[0], Coord::new(0, 14));
    assert_eq!(result.pv[1], Coord::new(8, 6)); // protocol 8,8
}
