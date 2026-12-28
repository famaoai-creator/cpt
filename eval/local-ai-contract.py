"""Exercise the provider boundary with native fixtures on Linux, Windows and macOS."""
import json
import os
import signal
import time
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from local_ai_fixture import red_square

suffix = ".exe" if sys.platform == "win32" else ""
client = Path(__file__).resolve().parents[1] / "target/debug" / ("cpt-local-ai" + suffix)
source = r'''
#![forbid(unsafe_code)]
use std::{io::Read,env,fs};
fn main(){
    let args:Vec<_>=env::args().collect();
    assert_eq!(args[1],"cpt.ai-worker/1");
    let exe=env::current_exe().unwrap();
    let mode=exe.file_stem().unwrap().to_str().unwrap();
    let mut input=Vec::new();
    std::io::stdin().take(65537).read_to_end(&mut input).unwrap();
    if args[2]=="capabilities" {
        assert!(input.is_empty());
        if mode=="ambiguous"{
            println!(r#"{{"schema":"cpt.ai-capabilities/1","execution":"remote","execution":"local","language":"ja","capabilities":{{"generate":"available"}}}}"#);
            return;
        }
        let execution=if mode=="remote" {"remote"} else {"local"};
        let state=if mode=="disabled" {"disabled"} else {"available"};
        println!(r#"{{"schema":"cpt.ai-capabilities/1","execution":"{execution}","language":"ja","capabilities":{{"generate":"{state}","stream":"{state}","listen":"{state}","search":"{state}","describe":"{state}","inspect":"{state}","illustrate":"{state}"}}}}"#);
        return;
    }
    fs::write(exe.with_extension("called"),b"1").unwrap();
    if mode=="stall"{std::thread::sleep(std::time::Duration::from_secs(10));return;}
    if mode=="disconnect"{return;}
    if mode=="fail"{eprintln!("PRIVATE");std::process::exit(1);}
    if mode=="large"{println!("{}","X".repeat(32769));return;}
    if mode=="wrong"{println!("{{}}");return;}
    if args[2]=="illustrate"{
        use std::io::Write;
        std::io::stdout().write_all(&fs::read(exe.with_extension("png")).unwrap()).unwrap();
    }else if args[2]=="listen"{
        if mode=="unfinished"{
            println!(r#"{{"schema":"cpt.ai-result/1","operation":"listen","result":{{"seq":0,"utterance":0,"startMs":0,"endMs":20,"final":false,"text":"ok"}}}}"#);
        }
        println!(r#"{{"schema":"cpt.ai-result/1","operation":"listen","result":{{"end":true}}}}"#);
    }else if args[2]=="stream"{
        println!(r#"{{"schema":"cpt.ai-result/1","operation":"stream","result":{{"text":"ok","final":true}}}}"#);
        if mode=="late"{std::process::exit(1);}
    }else{
        println!(r#"{{"schema":"cpt.ai-result/1","operation":"{}","result":{{"text":"ok"}}}}"#,args[2]);
    }
}
'''
with tempfile.TemporaryDirectory() as folder:
    root = Path(folder).resolve()
    src = root / "fixture.rs"
    src.write_text(source)
    exe = root / ("local" + suffix)
    subprocess.run(["rustc", "--edition=2021", src, "-o", exe], cwd=root, timeout=60, check=True)

    def run(op, modes, success, payload=b"PRIVATE"):
        programs = []
        for mode in modes:
            path = root / (mode + suffix)
            if not path.exists():
                shutil.copy(exe, path)
            programs.append(path)
        proc = subprocess.run([client, op, "ja", *programs], input=payload, capture_output=True, timeout=20)
        assert b"PRIVATE" not in proc.stdout + proc.stderr
        assert (proc.returncode == 0) == success, proc.stderr
        if op == "listen":
            result = json.loads(proc.stdout)["result"]
            if success:
                assert result == {"end": True}
            else:
                assert result["final"] is False and "end" not in result
                assert json.loads(proc.stderr)["schema"] == "cpt.error/1"
        elif success and op == "illustrate":
            assert proc.stdout == png
        elif success:
            assert json.loads(proc.stdout)["result"]["text"] == "ok"
        else:
            assert not proc.stdout and json.loads(proc.stderr)["schema"] == "cpt.error/1"

    png = red_square(128)
    for bad in (red_square(4097), png[:8], png + b"PRIVATE", png[:33] + png[-12:]):
        run("inspect", ["local"], False, bad)
        (root / "broken.png").write_bytes(bad)
        run("illustrate", ["broken"], False)
    run("describe", ["picture"], True, png)
    (root / "picture.png").write_bytes(png)
    run("illustrate", ["picture"], True)
    run("generate", ["ambiguous"], False)
    assert not (root / "ambiguous.called").exists()
    run("search", ["local"], False, b'{"query":" ","query":"ok","documents":[{"id":"a","text":"ok"}]}')
    run("listen", ["unfinished", "local"], False, b"12")
    run("listen", ["silence"], True, b"12")
    run("generate", ["remote", "disabled"], False)
    for mode in ("large", "wrong", "fail"):
        run("generate", [mode, "local"], False)
    run("stream", ["late", "local"], False)
    run("stream", ["disconnect", "local"], False)
    if os.name == "posix":
        stalled = root / "stall"
        shutil.copy(exe, stalled)
        with subprocess.Popen([client, "stream", "ja", stalled, exe], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as process:
            process.stdin.write(b"PRIVATE")
            process.stdin.close()
            for _ in range(500):
                if (root / "stall.called").exists():
                    break
                time.sleep(.01)
            assert (root / "stall.called").exists()
            process.send_signal(signal.SIGINT)
            assert process.wait(timeout=4) != 0 and not process.stdout.read()
            assert "cancelled" in json.load(process.stderr)["error"]
    assert not (root / "local.called").exists()
    run("generate", ["remote", "disabled", "local"], True)
    run("stream", ["local"], True)
    assert (root / "local.called").exists()
    assert not (root / "remote.called").exists() and not (root / "disabled.called").exists()
print("local AI worker contract passed")
