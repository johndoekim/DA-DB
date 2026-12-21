//! 측정 스크립트 시험용 가짜 앱. 창을 띄우지 않고 앱이 스크립트와 한 약속(환경변수와 결과 파일)만 지킨다.
//! `rustc`로 바로 빌드한다(`test_measure.ps1`).
//!
//! - `DADB_FAKE_MODES`: 쉼표로 나눈 동작. 실행한 순서대로 하나씩 쓰고, 다 쓰면 마지막 것을 되풀이한다.
//!   `ok`, `die`(바로 종료 코드 3), `die_loaded`(적재 줄을 쓴 뒤 3), `hang`(끝나지 않음), `inactive`(창 비활성),
//!   `unmeasured`(시나리오마다 첫 프레임을 못 잼), `small`(창이 요청보다 작게 뜸), `v4`(앞 빌드의 결과 형식)
//! - `DADB_FAKE_COUNT`: 실행한 횟수를 적는 파일
//! - 파일 이름에 `slow`가 들면 프레임 작업과 시작이 두 배 안팎으로 느리고, `late`가 들면 시작이 1초를 넘는다.

use std::fs::OpenOptions;
use std::io::Write as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs, process, thread};

fn mode() -> String {
    let modes = env::var("DADB_FAKE_MODES").unwrap_or_else(|_| "ok".to_owned());
    let modes: Vec<&str> = modes.split(',').collect();
    let run = env::var("DADB_FAKE_COUNT").map_or(0, |path| {
        let run = fs::read_to_string(&path)
            .ok()
            .and_then(|text| text.trim().parse::<usize>().ok())
            .unwrap_or(0);
        fs::write(&path, (run + 1).to_string()).expect("횟수를 적지 못했다");
        run
    });
    modes[run.min(modes.len() - 1)].to_owned()
}

fn is_named(word: &str) -> bool {
    env::current_exe().is_ok_and(|path| path.to_string_lossy().contains(word))
}

fn append(path: &str, text: &str) {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .expect("결과 파일에 쓰지 못했다");
}

fn scroll(path: &str, mode: &str) {
    append(path, "loaded 10\n");
    if mode == "die_loaded" {
        process::exit(3);
    }
    thread::sleep(Duration::from_secs(2));
    let scenarios = env::var("DADB_SCROLL_PROBE_SCENARIOS").expect("시나리오가 없다");
    let work = if is_named("slow") { 10_000 } else { 5_000 };
    let active = mode != "inactive";
    let actual = if mode == "small" { "1000x700" } else { "1280x800" };
    let (format, skim) = if mode == "v4" {
        ("v4", String::new())
    } else {
        let skim = env::var("DADB_SCROLL_PROBE_SKIM").unwrap_or_else(|_| "on".to_owned());
        let mmcss = env::var("DADB_SCROLL_PROBE_MMCSS").unwrap_or_else(|_| "off".to_owned());
        ("v5", format!(" skim={skim} mmcss={mmcss}"))
    };
    let mut text = format!(
        "# frame-probe {format} window=1280x800 actual={actual} physical={actual} scale=1 refresh_hz=59.0 \
         active={active} rows=100000 scenarios={scenarios} cycles_per_us=- cycles_per_us_end=- \
         journal_lost=0 throttle=default/default sql=default panel=-{skim}\n"
    );
    for scenario in scenarios.split(',') {
        for frame in 0..20u64 {
            let at = frame * 16_667;
            let measured = if mode == "unmeasured" && frame == 0 {
                "-".to_owned()
            } else {
                (work + frame * 10).to_string()
            };
            text.push_str(&format!(
                "{scenario}\t{measured}\t{work}\t0\t1000\t2000\t1500\t{work}\t{frame}\t{at}\t0\n"
            ));
        }
    }
    text.push_str("done\n");
    append(path, &text);
}

fn main() {
    let mode = mode();
    if mode == "die" {
        process::exit(3);
    }
    if mode == "hang" {
        thread::sleep(Duration::from_secs(600));
    }
    if let Ok(path) = env::var("DADB_STARTUP_PROBE") {
        let start = match () {
            () if is_named("late") => 1200,
            () if is_named("slow") => 600,
            () => 200,
        };
        thread::sleep(Duration::from_millis(start));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("시계가 1970년 앞이다");
        append(&path, &now.as_millis().to_string());
    } else if let Ok(path) = env::var("DADB_SCROLL_PROBE") {
        scroll(&path, &mode);
    } else {
        // 대기 메모리: 스크립트가 끝낼 때까지 떠 있는다.
        thread::sleep(Duration::from_secs(600));
    }
}
