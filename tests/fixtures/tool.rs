use std::{env, ffi::OsStr, fs, path::Path, process};

fn main() {
    let mut args = env::args_os().skip(1);
    let first = args.next().expect("expected a tool argument");
    if first == "--version" {
        assert!(args.next().is_none());
        println!("{}", env!("CPT_TEST_TOOL_VERSION"));
    } else if first == "-c" {
        assert_eq!(args.next().as_deref(), Some(OsStr::new("import pytool")));
        assert!(args.next().is_none());
        println!("ok");
    } else if args.next().is_none() && Path::new(&first).is_file() {
        let text = fs::read_to_string(first).expect("read test input");
        print!("{}", text.to_ascii_uppercase());
    } else {
        eprintln!("invalid test tool arguments");
        process::exit(1);
    }
}
