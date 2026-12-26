//! 托盘图标：32x32 正方形，分左右两半，中间 2px 透明缝。
//! 左半=本地网络（整列实色）；右半再上下分：上半=港澳台海外，下半=Google 等特殊网络（需翻墙），
//! 上下两半之间也用 2px 透明横缝分隔（仅右半）。
//! 手写 AND/XOR 位图 + CreateIcon，零图像库依赖。

use crate::win32::{CreateIcon, GetModuleHandleW, HICON};

pub const SIZE: i32 = 32;

#[derive(Clone, Copy)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub const GREEN: Rgb = Rgb(52, 199, 89);
pub const YELLOW: Rgb = Rgb(255, 179, 0);
pub const RED: Rgb = Rgb(255, 69, 58);
pub const GRAY: Rgb = Rgb(150, 150, 150);

/// 生成图标像素缓冲（XOR 32bpp BGRA 自上而下 + AND 1bpp）。left=本地网络半区；
/// right_upper=右半上半（港澳台海外）；right_lower=右半下半（Google 等特殊网络）；
/// probe_dot=true 时在底部中间叠一个蓝色探测圆点（正在探测时显示，探测完成消失）。
pub fn icon_buffers(left: Rgb, right_upper: Rgb, right_lower: Rgb, probe_dot: bool) -> (Vec<u8>, Vec<u8>) {
    let n = SIZE as usize;
    // XOR 掩码：每像素 32bpp，BGR 顺序。
    // 行序实测为「行 0 = 顶行」：曾按 DIB 自底向上翻转（sy = n-1-y），
    // 结果右半上下颠倒（港澳台沉底）。这里直接按 y 写入。
    let mut xor = vec![0u8; n * n * 4];
    // AND 掩码：1bpp，每行 4 字节，1=透明 0=着色；初值全 1（透明），方形内清位才着色。
    let mut and = vec![0xFFu8; n * ((n + 31) / 32) * 4];

    let gap = 15usize; // 透明缝起点：竖缝=列 15、16（全高）；横缝=行 15、16（仅右半）

    for y in 0..n {
        for x in 0..n {
            // 竖直透明缝：列 15、16，全高（分隔左右两半）。
            let in_v_gap = x == gap || x == gap + 1;
            // 水平透明缝：行 15、16，仅右半（x>16），分隔右半上下两半。
            let in_h_gap = (y == gap || y == gap + 1) && x > gap + 1;
            if in_v_gap || in_h_gap {
                continue; // AND 位保持 1（透明）
            }
            // 左半=本地；右半上半=港澳台海外，右半下半=Google 等特殊网络
            let c = if x < gap {
                left
            } else if y < gap {
                right_upper
            } else {
                right_lower
            };
            let off = (y * n + x) * 4;
            xor[off] = c.2; // B
            xor[off + 1] = c.1; // G
            xor[off + 2] = c.0; // R
            xor[off + 3] = 255;
            let aoff = y * n / 8 + x / 8;
            and[aoff] &= !(0x80 >> (x % 8)); // 0 = 不透明
        }
    }

    if probe_dot {
        // 底部蓝色探测横条：整幅宽（列 0..n，左右拉满贴边）、
        // 高 6 行（贴底部 n-6..n-1）。比圆点宽得多，托盘小尺寸下更醒目。
        // 覆盖在透明竖缝与两侧色块之上，故需同时清 AND 位使其不透明。
        let bx0 = 0;
        let bx1 = n;
        let by0 = n - 6;
        for y in by0..n {
            for x in bx0..bx1 {
                let off = (y * n + x) * 4;
                xor[off] = 255; // B
                xor[off + 1] = 122; // G
                xor[off + 2] = 0; // R  → RGB(0,122,255)
                xor[off + 3] = 255;
                let aoff = y * n / 8 + x / 8;
                and[aoff] &= !(0x80 >> (x % 8)); // 不透明
            }
        }
    }

    (xor, and)
}

/// 生成图标句柄。参数同 icon_buffers。
pub fn make_icon(left: Rgb, right_upper: Rgb, right_lower: Rgb, probe_dot: bool) -> HICON {
    let (xor, and) = icon_buffers(left, right_upper, right_lower, probe_dot);
    let hinst = unsafe {
        GetModuleHandleW(std::ptr::null())
    };
    let hicon = unsafe { CreateIcon(hinst, SIZE, SIZE, 1, 32, and.as_ptr(), xor.as_ptr()) };
    // CreateIcon 内部会复制像素数据，无需释放缓冲区
    hicon
}

/// 调试：把图标 XOR/AND 掩码转成 24bpp BMP 文件字节（行序自底向上），
/// 透明像素填浅灰 (200,200,200)，便于肉眼核对图标形状与探测圆点。
pub fn bmp_bytes(xor: &[u8], and: &[u8]) -> Vec<u8> {
    let n = SIZE as usize;
    let row_bytes = n * 3;
    let mut out: Vec<u8> = Vec::with_capacity(54 + row_bytes * n);
    out.push(b'B');
    out.push(b'M');
    out.extend_from_slice(&((54 + row_bytes * n) as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(n as i32).to_le_bytes());
    out.extend_from_slice(&(n as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in (0..n).rev() {
        for x in 0..n {
            let aoff = y * n / 8 + x / 8;
            let transparent = and[aoff] & (0x80 >> (x % 8)) != 0;
            let off = (y * n + x) * 4;
            if transparent {
                out.extend_from_slice(&[200, 200, 200]);
            } else {
                out.push(xor[off]);
                out.push(xor[off + 1]);
                out.push(xor[off + 2]);
            }
        }
    }
    out
}
