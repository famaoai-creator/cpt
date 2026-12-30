//! Opt-in, single sample. Output is advisory and never written to the grade file.
use cpt_console::{panels, source};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).take(7).collect();
    let [flag, exe, c, id, sample, role] = args.as_slice() else {
        return Err("usage: queue_assess --send-for-review CPT_PATH COMPARTMENT QUESTION SAMPLE ROLE".into());
    };
    if flag != "--send-for-review" {
        return Err("expected --send-for-review".into());
    }
    let exe = source::find_cpt(Some(exe.as_ref()))?;
    let root = source::find_root(None, &std::env::current_dir().map_err(|_| "missing working directory")?)?;
    let (compartments, _) = source::labels(&exe, &root);
    let src = source::Source { exe, root, compartments, person: None, person_until: None, refresh: None };
    println!("{}", panels::review_one(&src, c, id, sample, role)?);
    Ok(())
}
