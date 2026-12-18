//! Précompression de l'interface statique (`basketland-server precompress
//! <dossier>`, lancée au build de l'image sur `out/`) : à côté de chaque
//! fichier texte, une variante `.br` (brotli 11) et `.gz` (gzip 9), que
//! `static_site` sert selon `Accept-Encoding`. Une variante qui ne gagne rien
//! n'est pas écrite (et une ancienne est supprimée).

use std::io::Write;
use std::path::Path;

/// Extensions précompressées (les images et polices le sont déjà).
pub const EXTENSIONS: [&str; 9] = [
    "html",
    "txt",
    "js",
    "mjs",
    "css",
    "json",
    "svg",
    "xml",
    "webmanifest",
];

/// En dessous, l'en-tête de compression mange le gain.
const MIN_SIZE: usize = 256;

pub fn is_compressible(file: &Path) -> bool {
    file.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn brotli(data: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / 3);
    {
        let mut w = brotli::CompressorWriter::new(&mut out, 64 * 1024, 11, 22);
        w.write_all(data)?;
        w.flush()?;
    }
    Ok(out)
}

fn gzip(data: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut w = flate2::write::GzEncoder::new(
        Vec::with_capacity(data.len() / 3),
        flate2::Compression::best(),
    );
    w.write_all(data)?;
    w.finish()
}

fn with_suffix(file: &Path, suffix: &str) -> std::path::PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(suffix);
    s.into()
}

/// Variantes d'un fichier ; `true` si au moins une a été écrite.
fn compress_file(file: &Path) -> std::io::Result<bool> {
    let data = std::fs::read(file)?;
    let mut wrote = false;
    for (suffix, enc) in [
        (".br", brotli as fn(&[u8]) -> std::io::Result<Vec<u8>>),
        (".gz", gzip),
    ] {
        let dest = with_suffix(file, suffix);
        let packed = if data.len() >= MIN_SIZE {
            Some(enc(&data)?)
        } else {
            None
        };
        match packed {
            Some(p) if p.len() < data.len() => {
                // Écriture atomique : le serveur peut lire pendant ce temps.
                let tmp = with_suffix(file, &format!("{suffix}.tmp"));
                std::fs::write(&tmp, &p)?;
                std::fs::rename(&tmp, &dest)?;
                wrote = true;
            }
            _ => {
                let _ = std::fs::remove_file(&dest);
            }
        }
    }
    Ok(wrote)
}

/// Précompresse tout `dir` (récursif) ; renvoie le nombre de fichiers traités.
pub fn precompress_dir(dir: &Path) -> std::io::Result<usize> {
    let mut n = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d)? {
            let entry = entry?;
            let path = entry.path();
            let ty = entry.file_type()?;
            if ty.is_dir() {
                stack.push(path);
            } else if ty.is_file() && is_compressible(&path) && compress_file(&path)? {
                n += 1;
            }
        }
    }
    Ok(n)
}

/// `basketland-server precompress <dossier>` : code de sortie.
pub fn run(args: &[String]) -> i32 {
    let Some(dir) = args.first() else {
        eprintln!("usage : basketland-server precompress <dossier>");
        return 2;
    };
    match precompress_dir(Path::new(dir)) {
        Ok(n) => {
            println!("{n} fichiers précompressés (.br, .gz) dans {dir}");
            0
        }
        Err(e) => {
            eprintln!("précompression de {dir} : {e}");
            1
        }
    }
}
