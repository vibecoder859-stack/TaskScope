use std::{env, fs, path::PathBuf, process::Command};

const SIZE: usize = 64;

// Generate the same pulse mark for the native window and the Explorer icon.
fn pixels() -> Vec<u8> {
    let path = [
        (0.12, 0.54),
        (0.33, 0.54),
        (0.43, 0.23),
        (0.58, 0.77),
        (0.69, 0.46),
        (0.76, 0.54),
        (0.88, 0.54),
    ];
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let x = (x as f32 + 0.5) / SIZE as f32;
            let y = (y as f32 + 0.5) / SIZE as f32;
            let distance = (x - x.clamp(0.24, 0.76)).hypot(y - y.clamp(0.24, 0.76));
            let pulse = path.windows(2).any(|pair| {
                let (u, v) = pair[0];
                let (dx, dy) = (pair[1].0 - u, pair[1].1 - v);
                let t = (((x - u) * dx + (y - v) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
                (x - u - t * dx).hypot(y - v - t * dy) < 0.036
            });
            let alpha = ((0.24 - distance) * SIZE as f32 * 255.).clamp(0., 255.) as u8;
            rgba.extend(if pulse {
                [13, 17, 23, alpha]
            } else {
                [91, 220, 198, alpha]
            });
        }
    }
    rgba
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rgba = pixels();
    fs::write(out.join("icon.rgba"), &rgba).unwrap();
    if env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-gnu") {
        return;
    }
    // ICONDIR, one ICONDIRENTRY and a 32-bit bottom-up DIB plus an AND mask.
    let size = SIZE as u32;
    let mut ico = vec![0, 0, 1, 0, 1, 0, size as u8, size as u8, 0, 0, 1, 0, 32, 0];
    let image_bytes = size * size * 4;
    let mask_bytes = size * size / 8;
    for field in [
        40 + image_bytes + mask_bytes,
        22,
        40,
        size,
        2 * size,
        0x0020_0001,
        0,
        image_bytes,
        0,
        0,
        0,
        0,
    ] {
        ico.extend(field.to_le_bytes());
    }
    for row in rgba.as_chunks::<{ SIZE * 4 }>().0.iter().rev() {
        for p in row.as_chunks::<4>().0 {
            ico.extend([p[2], p[1], p[0], p[3]])
        }
    }
    ico.resize(ico.len() + mask_bytes as usize, 0);
    fs::write(out.join("app.ico"), ico).unwrap();
    fs::write(out.join("app.manifest"), include_bytes!("app.manifest")).unwrap();
    println!("cargo:rerun-if-changed=app.manifest");
    fs::write(
        out.join("app.rc"),
        "1 ICON \"app.ico\"\n1 24 \"app.manifest\"\n",
    )
    .unwrap();
    if Command::new("windres")
        .current_dir(&out)
        .args(["app.rc", "-O", "coff", "-o", "app.o"])
        .status()
        .is_ok_and(|s| s.success())
    {
        println!(
            "cargo:rustc-link-arg-bin=taskmgr={}",
            out.join("app.o").display()
        );
    }
}
