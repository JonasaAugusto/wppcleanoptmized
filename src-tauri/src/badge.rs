//! Desenho do badge de não lidas (overlay da barra de tarefas e ícone do tray).
//! Gera RGBA em memória, sem dependências de imagem ou fontes.

const RED: [u8; 4] = [220, 38, 38, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
const OVERLAY_SIZE: u32 = 32;

/// Fonte 3x5; cada linha usa os 3 bits menos significativos.
fn glyph(c: char) -> [u8; 5] {
    match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '+' => [0b000, 0b010, 0b111, 0b010, 0b000],
        _ => [0; 5],
    }
}

/// Rótulo exibido dentro do badge.
fn label(count: u32) -> String {
    if count > 9 {
        "9+".to_string()
    } else {
        count.to_string()
    }
}

fn put(buf: &mut [u8], width: u32, x: u32, y: u32, color: [u8; 4]) {
    let i = ((y * width + x) * 4) as usize;
    buf[i..i + 4].copy_from_slice(&color);
}

/// Pinta um disco vermelho com a contagem, centrado em (cx, cy).
fn draw(buf: &mut [u8], width: u32, height: u32, cx: f32, cy: f32, radius: f32, count: u32) {
    // Disco com borda suavizada por superamostragem 3x3.
    for y in 0..height {
        for x in 0..width {
            let mut hits = 0u32;
            for sy in 0..3 {
                for sx in 0..3 {
                    let dx = x as f32 + (sx as f32 + 0.5) / 3.0 - cx;
                    let dy = y as f32 + (sy as f32 + 0.5) / 3.0 - cy;
                    if dx * dx + dy * dy <= radius * radius {
                        hits += 1;
                    }
                }
            }
            if hits == 0 {
                continue;
            }
            let a = hits as f32 / 9.0;
            let i = ((y * width + x) * 4) as usize;
            let under_a = buf[i + 3] as f32 / 255.0;
            let out_a = a + under_a * (1.0 - a);
            for c in 0..3 {
                let v = (RED[c] as f32 * a + buf[i + c] as f32 * under_a * (1.0 - a)) / out_a;
                buf[i + c] = v.round() as u8;
            }
            buf[i + 3] = (out_a * 255.0).round() as u8;
        }
    }

    let text = label(count);
    let columns = (text.len() as u32) * 4 - 1;
    // Maior escala inteira cuja caixa de texto ainda cabe dentro do disco.
    let diagonal = ((columns * columns + 25) as f32).sqrt();
    let scale = ((radius * 2.0 * 0.9 / diagonal).floor() as u32).max(1);
    let left = (cx - (columns * scale) as f32 / 2.0).round().max(0.0) as u32;
    let top = (cy - (5 * scale) as f32 / 2.0).round().max(0.0) as u32;

    for (index, c) in text.chars().enumerate() {
        for (row, bits) in glyph(c).iter().enumerate() {
            for col in 0..3u32 {
                if bits & (0b100 >> col) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = left + (index as u32 * 4 + col) * scale + dx;
                        let y = top + row as u32 * scale + dy;
                        if x < width && y < height {
                            put(buf, width, x, y, WHITE);
                        }
                    }
                }
            }
        }
    }
}

/// Ícone de overlay (quadrado, fundo transparente) para a barra de tarefas.
pub fn overlay(count: u32) -> (Vec<u8>, u32, u32) {
    let size = OVERLAY_SIZE;
    let mut buf = vec![0u8; (size * size * 4) as usize];
    let center = size as f32 / 2.0;
    draw(&mut buf, size, size, center, center, center, count);
    (buf, size, size)
}

/// Cópia do ícone base com o badge no canto inferior direito.
pub fn on_icon(base: &[u8], width: u32, height: u32, count: u32) -> Vec<u8> {
    let mut buf = base.to_vec();
    let radius = width.min(height) as f32 * 0.34;
    draw(
        &mut buf,
        width,
        height,
        width as f32 - radius,
        height as f32 - radius,
        radius,
        count,
    );
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotulo_limita_em_nove() {
        assert_eq!(label(1), "1");
        assert_eq!(label(9), "9");
        assert_eq!(label(10), "9+");
        assert_eq!(label(u32::MAX), "9+");
    }

    #[test]
    fn overlay_tem_disco_e_texto() {
        let (buf, w, h) = overlay(12);
        assert_eq!(buf.len(), (w * h * 4) as usize);
        assert_eq!(buf[3], 0, "canto deve ser transparente");
        assert!(buf.chunks(4).any(|p| p == RED));
        assert!(buf.chunks(4).any(|p| p == WHITE));
    }

    #[test]
    fn badge_preserva_tamanho_e_canto_oposto() {
        for size in [16u32, 32, 256] {
            let base = vec![7u8; (size * size * 4) as usize];
            let out = on_icon(&base, size, size, 3);
            assert_eq!(out.len(), base.len());
            assert_eq!(&out[..4], &base[..4]);
            assert_ne!(out, base);
        }
    }
}
