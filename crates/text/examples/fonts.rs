//! What font discovery actually finds on this machine.

use stage_text::Cut;
use stage_text::discover::Library;

fn main() {
    let dirs: Vec<String> = std::env::args().skip(1).collect();
    let dirs = if dirs.is_empty() {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        vec![format!("{windir}/Fonts")]
    } else {
        dirs
    };

    let start = std::time::Instant::now();
    let library = Library::scan(&dirs);
    let elapsed = start.elapsed();

    println!(
        "{} faces, {} families, {} skipped, in {:.0} ms",
        library.fonts().len(),
        library.families().len(),
        library.skipped().len(),
        elapsed.as_secs_f64() * 1000.0
    );

    for want in ["Arial", "Times New Roman", "Segoe UI Emoji", "New Computer Modern Math"] {
        match library.find(want, Cut::BOLD) {
            Some(r) => println!(
                "  {want:<26} -> {} ({}) {}",
                r.file.family,
                r.file.subfamily.as_deref().unwrap_or("-"),
                if r.exact { "" } else { "SUBSTITUTED CUT" }
            ),
            None => println!("  {want:<26} -> not found"),
        }
    }

    println!("\nA name that does not exist:\n");
    println!("{}", library.missing("Helvetica Neue", Cut::REGULAR));

    if !library.skipped().is_empty() {
        println!("\nskipped:");
        for s in library.skipped().iter().take(8) {
            println!("  {}: {}", s.path.display(), s.reason);
        }
    }
}
