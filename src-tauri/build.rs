use std::{fs, path::PathBuf};

fn write_icon() -> std::io::Result<PathBuf> {
    const SIZE: usize = 32;
    let directory = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("icons/generated");
    fs::create_dir_all(&directory)?;
    let path = directory.join("icon.ico");
    let mut data = Vec::with_capacity(22 + 40 + SIZE * SIZE * 4 + SIZE * 4);
    data.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    data.extend_from_slice(&[SIZE as u8, SIZE as u8, 0, 0, 1, 0, 32, 0]);
    let image_size = (40 + SIZE * SIZE * 4 + SIZE * 4) as u32;
    data.extend_from_slice(&image_size.to_le_bytes());
    data.extend_from_slice(&22_u32.to_le_bytes());
    data.extend_from_slice(&40_u32.to_le_bytes());
    data.extend_from_slice(&(SIZE as i32).to_le_bytes());
    data.extend_from_slice(&((SIZE * 2) as i32).to_le_bytes());
    data.extend_from_slice(&1_u16.to_le_bytes());
    data.extend_from_slice(&32_u16.to_le_bytes());
    data.extend_from_slice(&0_u32.to_le_bytes());
    data.extend_from_slice(&((SIZE * SIZE * 4) as u32).to_le_bytes());
    data.extend_from_slice(&[0; 16]);
    for y in (0..SIZE).rev() {
        for x in 0..SIZE {
            let corner_x = if x < 6 { 6 - x } else if x > 25 { x - 25 } else { 0 };
            let corner_y = if y < 6 { 6 - y } else if y > 25 { y - 25 } else { 0 };
            let inside = corner_x * corner_x + corner_y * corner_y <= 36;
            let check = (8..=14).contains(&x) && (y as isize - (x as isize + 8)).abs() <= 1
                || (14..=24).contains(&x) && (y as isize - (36 - x as isize)).abs() <= 1;
            let pixel = if !inside { [0, 0, 0, 0] } else if check { [255, 255, 255, 255] } else { [155, 91, 57, 255] };
            data.extend_from_slice(&pixel);
        }
    }
    data.extend_from_slice(&[0; SIZE * 4]);
    fs::write(&path, data)?;
    Ok(path)
}

fn main() {
    let icon = write_icon().expect("create application icon");
    let attributes = tauri_build::Attributes::new()
        .windows_attributes(tauri_build::WindowsAttributes::new().window_icon_path(icon));
    tauri_build::try_build(attributes).expect("prepare desktop application");
}
