// Native executable fixture: no shell, network, credentials, or third-party crates.
use std::io::{self, BufRead, Write};
fn main() {
    let home = std::path::PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
    assert_eq!(std::env::args().skip(1).collect::<Vec<_>>(), ["app-server", "--listen", "stdio://"]);
    let mut stage = 0;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        if stage == 0 {
            assert!(line.contains("\"initialize\""));
            println!("{{\"id\":0,\"result\":{{}}}}");
        } else if stage == 1 {
            assert!(line.contains("\"initialized\""));
        } else {
            assert_eq!(stage, 2);
            assert!(line.contains("\"account/usage/read\""));
            println!("{}", std::fs::read_to_string(home.join("official-response.json")).unwrap());
        }
        io::stdout().flush().unwrap();
        stage += 1;
    }
}
