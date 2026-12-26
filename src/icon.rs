//! 托盘图标：32x32 正方形，分左右两半，中间 2px 透明缝。
//! 右半再上下分：上半=港澳台海外，下半=Google 等特殊网络（需翻墙）。
//! 手写 AND/XOR 位图 + CreateIcon，零图像库依赖。

use crate::win32::{CreateIcon, GetModuleHandleW, HICON};

pub const SIZE: i32 = 32;

#[derive(Clone, Copy)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub const GREEN: Rgb = Rgb(52, 199, 89);
pub const YELLOW: Rgb = Rgb(255, 179, 0);
pub const RED: Rgb = Rgb(255, 69, 58);
pub const GRAY: Rgb = Rgb(150, 150, 150);

/// 生成图标句柄。left=本地网络半区；right_upper=右半上半（港澳台海外）；right_lower=右半下半（Google 等特殊网络）。
pub fn make_icon(left: Rgb, right_upper: Rgb, right_lower: Rgb) -> HICON {
    let n = SIZE as usize;
    // XOR 掩码：每像素 32bpp，BGR 顺序。
    // 行序实测为「行 0 = 顶行」：曾按 DIB 自底向上翻转（sy = n-1-y），
    // 结果右半上下颠倒（港澳台沉底）。这里直接按 y 写入。
    let mut xor = vec![0u8; n * n * 4];
    // AND 掩码：1bpp，每行 4 字节，1=透明 0=着色；初值全 1（透明），方形内清位才着色。
    let mut and = vec![0xFFu8; n * ((n + 31) / 32) * 4];

    let gap_l = 15usize; // 中间 2px 透明缝（列 15、16）
    let half = n / 2; // 右半上下分界行

    for y in 0..n {
        for x in 0..n {
            let in_gap = x == gap_l || x == gap_l + 1;
            if !in_gap {
                // 左半=本地；右半上半=港澳台海外，右半下半=Google 等特殊网络
                let c = if x < gap_l {
                    left
                } else if y < half {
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
    }

    let hinst = unsafe {
        GetModuleHandleW(std::ptr::null())
    };
    let hicon = unsafe { CreateIcon(hinst, SIZE, SIZE, 1, 32, and.as_ptr(), xor.as_ptr()) };
    // CreateIcon 内部会复制像素数据，无需释放缓冲区
    hicon
}