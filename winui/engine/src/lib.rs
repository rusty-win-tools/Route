#[path = r"..\..\..\src\input.rs"]
pub mod input;
pub mod launch {
    pub fn check_input(value: &str) -> anyhow::Result<String> {
        let path = crate::input::local_path(value)?;
        // Code accepts both regular files and directories. No program lookup here.
        check_local(&path, App::Code)?;
        Ok(path)
    }

    include!(r"..\..\..\src\launch.rs");
}
pub mod rules {
    use crate as pulse_ui;
    include!(r"..\..\..\src\rules.rs");
}

fn save(path: &std::path::Path, data: Vec<u8>) -> std::io::Result<()> {
    use std::{fs, io::Write};
    let pending = path.with_added_extension(format!("{}.pending", std::process::id()));
    let mut file = fs::File::create_new(&pending)?;
    let result = (|| {
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&pending, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
    result
}
