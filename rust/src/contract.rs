//! Machine-readable contract (`dvdcc contract --json`), in the shape the AI
//! Video Production OS registry reads (skill_id, version, contract_version,
//! provides, dependencies, not_provided). The same as `dvdcc/contract.py`.

use crate::py::Json;

pub const SKILL_ID: &str = "dvdcc";
pub const CONTRACT_VERSION: &str = "1.1";

fn s(v: &str) -> Json {
    Json::Str(v.to_string())
}

fn obj(items: Vec<(&str, Json)>) -> Json {
    Json::Obj(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn strs(v: &[&str]) -> Json {
    Json::List(v.iter().map(|x| s(x)).collect())
}

fn tools() -> Json {
    Json::List(vec![
        obj(vec![
            ("tool_id", s("dvdcc/captions")),
            ("kind", s("cli")),
            ("writes_media", Json::Bool(true)),
            ("mutates_input", Json::Bool(true)),
            ("description", s("Put line-21 closed captions (CEA-608, CC1) from a Scenarist .scc or subtitles (.srt, .vtt, .ass, .txt) into the GOP user data of a DVD's MPEG-2 video, without re-encoding; in place unless -o is given")),
            ("argv", strs(&["<video.m2v>", "<captions>", "[-o <out.m2v>]", "[--offset <seconds|timecode>]", "[--top]"])),
        ]),
        obj(vec![
            ("tool_id", s("dvdcc/check")),
            ("kind", s("cli")),
            ("writes_media", Json::Bool(false)),
            ("mutates_input", Json::Bool(false)),
            ("description", s("Report, cue by cue, what of a subtitle file (.srt, .vtt, .ass, .txt) CEA-608 pop-on captions cannot carry as written: characters outside the caption set (such as Japanese), lines over 32 columns, more than 4 rows, vertical text, pictures (an image script's cues, which carry no caption); writes nothing")),
            ("argv", strs(&["check", "<subtitles>", "[--json]"])),
        ]),
    ])
}

/// The contract.
pub fn contract() -> Json {
    obj(vec![
        ("skill_id", s(SKILL_ID)),
        ("id", s(SKILL_ID)),
        ("version", s(crate::VERSION)),
        ("contract_version", s(CONTRACT_VERSION)),
        (
            "provides",
            Json::List(vec![
                obj(vec![
                    ("id", s("dvd.closed_captions")),
                    ("lifecycle", s("EXPERIMENTAL")),
                    ("tool_id", s("dvdcc/captions")),
                ]),
                obj(vec![
                    ("id", s("dvd.closed_captions.check")),
                    ("lifecycle", s("EXPERIMENTAL")),
                    ("tool_id", s("dvdcc/check")),
                ]),
            ]),
        ),
        // No Skill dependencies (ffmpeg-skill is not used).
        ("dependencies", Json::List(vec![])),
        ("external_tools", Json::List(vec![])),
        (
            "not_provided",
            strs(&[
                "encoding the MPEG-2 video",
                "subtitles as pictures (vtskit.subtitles)",
                "PAL video (line 21 is NTSC)",
                "network access of any kind",
            ]),
        ),
        ("tools", tools()),
        (
            "python_api",
            s("dvdcc.captions.load, dvdcc.captions.check, dvdcc.captions.inject_file"),
        ),
        (
            "execution",
            obj(vec![
                (
                    "canonical_invocation",
                    strs(&["dvdcc", "contract", "--json"]),
                ),
                ("network", Json::Bool(false)),
                ("shell", Json::Bool(false)),
            ]),
        ),
    ])
}

#[cfg(test)]
mod tests {
    #[test]
    fn matches_the_committed_file() {
        let want = include_str!("../../contract/contract.json");
        let got = crate::py::json_dumps(&super::contract(), true) + "\n";
        assert_eq!(got, want);
    }
}
