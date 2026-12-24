//! Windows 실행 파일에 아이콘과 버전 정보를 넣는다(#113). 다른 OS에서는 아무 일도 하지 않는다.

use std::env;

const RESOURCES: &str = "resources/windows";

fn main() {
    println!("cargo:rerun-if-changed={RESOURCES}");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let part = |name: &str| env::var(name).expect("Cargo가 버전을 넘긴다");
    let numbers = format!(
        "DADB_VERSION_NUMBERS={},{},{},0",
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH"),
    );
    let text = format!("DADB_VERSION_TEXT=\"{}\"", part("CARGO_PKG_VERSION"));

    embed_resource::compile(
        format!("{RESOURCES}/dadb.rc"),
        embed_resource::ParamsMacrosAndIncludeDirs([numbers, text], [RESOURCES]),
    )
    .manifest_required()
    .expect("아이콘과 버전 정보를 넣지 못하면 배포할 수 없다");
}
