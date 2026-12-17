//! DS Convolver 的 DSP：4 条**程序生成**的合成脉冲响应 + 直接时域 FIR 卷积 + 预延迟 + 湿声滤波 / 立体声宽度
//! + 干湿两路。
//!
//! **IR 是算出来的，不是采样文件。** ROOM / HALL / PLATE / SPRING 四条脉冲响应都用确定性 LCG 现算：噪声、
//! 指数衰减、低通 / 差分整形，再按面板上的手感参数整形——Start 跳过开头、Length 截掉尾巴、Stretch 把衰减
//! 拉长 / 压短、Fade In / Fade Out 给首尾加窗口、Tighten 让早期衰减更陡、Reverse 整条倒放——最后按**有效
//! 区间**归一化。不读采样文件、不碰磁盘：同一条 IR、同一组参数每次生成的结果都一样，工程换台机器打开还是
//! 同一个房间，所以安装包里也没有任何 .wav。
//!
//! 每条 IR 最多 [`MAX_TAPS`]（1024）抽头；四条 IR 的标称长度见 [`IR_MS`]，48 kHz 下是 288 / 1008 / 624 /
//! 816 抽头，真的长短不一（ROOM 短、HALL 长），而不是都被截到同一个上限。直接时域卷积在 1024 抽头 × 2 声道
//! × 48 kHz 下约 98M 次乘加，单核跑得动；不换 FFT 是因为 FFT 要多几块重叠缓冲、多一层延迟、代码也长得多，
//! 直接卷积零延迟，而且 Length 一拧就能把有效抽头砍短省 CPU。
//!
//! 信号链：预延迟环（最长 200 ms）→ 输入宽度（M/S）→ 直接 FIR 卷积（有效抽头 = IR 抽头 × Length 比例，
//! 起点按 Start 跳过）→ 湿声低切（一阶高通 20..1000 Hz）→ 湿声高切（一阶低通 1..20 kHz）→ 立体声宽度
//! （M/S）→ 与干声各自按 Dry / Wet 相加。全程 f32，没有 `unsafe`，也没有 `unwrap`：IR 与预延迟线只在
//! `new` / `set_sample_rate` 里分配，`process` 不分配、不 panic；采样率给 0 / NaN / 离谱的值时退回 48 kHz，
//! 参数一律夹回范围。

use std::sync::Arc;

use ds_kit::Meters;

/// 采样率兜底值：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率能接受的范围（Hz）：太小的算不出东西，太大的会分配出离谱的预延迟线。
const MIN_RATE: f64 = 1_000.0;
const MAX_RATE: f64 = 768_000.0;

/// 每条 IR 最多的抽头数。
pub const MAX_TAPS: usize = 1024;

/// 输入历史环的长度（2 的幂）：要比 [`MAX_TAPS`] 加上 Start 最多跳过的 512 抽头还长。
const HIST: usize = 2048;

/// 输入历史环的掩码（[`HIST`] 是 2 的幂）。
const HIST_MASK: usize = HIST - 1;

/// 四条 IR 的条数（ROOM / HALL / PLATE / SPRING）。
pub const IR_COUNT: usize = 4;

/// 预延迟最长 200 ms，与 `lib.rs` 里 Pre-Delay 的 `range` 对应。
const MAX_PREDELAY_S: f64 = 0.2;

/// 四条 IR 的标称设计长度（毫秒）。
///
/// 抽头数按当前采样率算，超过 [`MAX_TAPS`] 就截到 1024。48 kHz 下分别是 288 / 1008 / 624 / 816 抽头
/// （6.0 / 21.0 / 13.0 / 17.0 ms），四条的尾巴长度真的不同；面板上读的也是这个值（见 `lib.rs` 的井头）。
pub const IR_MS: [f64; 4] = [6.0, 21.0, 13.0, 17.0];

/// Length 参数（0..100）换算成 IR 的比例：20%..100%。再短就只剩一个咔哒声，没有混响的意思。
const MIN_LENGTH: f64 = 0.2;

/// 电平表上静音的底（dBFS），与 `ds_kit::SILENT` 一致。
const SILENT_DB: f32 = -90.0;

/// 采样率兜底：0、负数、NaN、小到算不出来的值都按 48 kHz 算，太大的一律夹到上限。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate >= MIN_RATE { rate.min(MAX_RATE) } else { FALLBACK_RATE }
}

/// 确定性的线性同余噪声源（Numerical Recipes 的常数，不依赖 `rand`）。
///
/// 同一个种子每次都给出同一串数，所以 IR 是可复现的：不需要把它存进工程。
struct Lcg {
    s: u32,
}

impl Lcg {
    const fn new(seed: u32) -> Self {
        // 种子 |1：0 是 LCG 的不动点，别让某个种子把噪声卡死。
        Self { s: seed | 1 }
    }

    fn next_u32(&mut self) -> u32 {
        self.s = self.s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.s
    }

    /// -1..1 的白噪声。
    fn unit(&mut self) -> f32 {
        // 取高 23 位：0..8388607，除以 2^22 再减 1 就是 -1..1。
        ((self.next_u32() >> 9) as f32) * (1.0 / 4_194_304.0) - 1.0
    }
}

/// 一次 `process` 用到的参数快照：都是夹过范围的整数，跟着 [`Convolver::set`] 更新。
///
/// 顺序与 `lib.rs` 的 `SETTINGS` 一致：ir、reverse、start、length、stretch、fade in、fade out、tighten、
/// pre-delay、low cut、hi cut、width、in width、dry、wet。
#[derive(Clone, Copy, PartialEq, Eq)]
struct Params {
    ir: i32,
    reverse: i32,
    start: i32,
    length: i32,
    stretch: i32,
    fadein: i32,
    fadeout: i32,
    tighten: i32,
    predelay: i32,
    lowcut: i32,
    hicut: i32,
    width: i32,
    in_width: i32,
    dry: i32,
    wet: i32,
}

impl Params {
    /// 新实例 / 新 DSP 的默认值，与面板上新插件的初始值一致（这样第一次 `set` 不用白白重建 IR）。
    const DEFAULT: Self = Self {
        ir: 1,
        reverse: 0,
        start: 0,
        length: 100,
        stretch: 100,
        fadein: 4,
        fadeout: 0,
        tighten: 35,
        predelay: 20,
        lowcut: 20,
        hicut: 200,
        width: 100,
        in_width: 100,
        dry: 100,
        wet: 35,
    };

    /// 只影响 IR 形状的那几个参数：变了才需要重新生成 IR。
    fn shapes_differ(&self, o: &Self) -> bool {
        self.ir != o.ir
            || self.reverse != o.reverse
            || self.start != o.start
            || self.length != o.length
            || self.stretch != o.stretch
            || self.fadein != o.fadein
            || self.fadeout != o.fadeout
            || self.tighten != o.tighten
    }
}

/// 4 条程序生成的合成脉冲响应、预延迟线、输入历史与湿声滤波器状态。
pub struct Convolver {
    rate: f64,
    /// 当前参数快照（夹过范围）。
    p: Params,
    /// 卷积从写指针往回先跳过多少抽头（Start）。
    skip: usize,
    /// 有效抽头数（Length 截断之后）。
    active: usize,
    /// 当前 IR：`ir[声道][抽头]`，已经按手感参数整形、归一化。
    ir: [[f32; MAX_TAPS]; 2],
    /// 预延迟之后的输入历史（两条 2048 格的环；比抽头数 + Start 的跳过量都长）。
    hist: [[f32; HIST]; 2],
    hist_pos: usize,
    /// 预延迟环形线（最长 200 ms，长度随采样率变）。
    pre: [Vec<f32>; 2],
    pre_pos: usize,
    /// 湿声低切的单极点状态：上一次的输入与输出，两条声道各一份。
    hp_x: [f32; 2],
    hp_y: [f32; 2],
    /// 湿声高切的单极点状态。
    lp_y: [f32; 2],
    /// 编辑器读的 IN / OUT 电平（`initialize` 时交进来，音频线程每块写一次）。
    meters: Option<Arc<Meters>>,
}

impl Convolver {
    /// 按采样率造一台新的卷积器（IR 在这里第一次生成）。
    pub fn new(rate: f64) -> Self {
        let mut c = Self {
            rate: FALLBACK_RATE,
            p: Params::DEFAULT,
            skip: 0,
            active: 0,
            ir: [[0.0; MAX_TAPS]; 2],
            hist: [[0.0; HIST]; 2],
            hist_pos: 0,
            pre: [Vec::new(), Vec::new()],
            pre_pos: 0,
            hp_x: [0.0; 2],
            hp_y: [0.0; 2],
            lp_y: [0.0; 2],
            meters: None,
        };
        c.set_sample_rate(rate);
        c
    }

    /// 换采样率：重开预延迟线、重算 IR、清掉手里的声音。
    ///
    /// 预延迟线只在这里（`new` 时也会经过）分配，所以音频线程的 `process` 里没有分配。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sanitize_rate(rate);
        // 预延迟线：200 ms + 两格余量（读指针永远不追到写指针）。
        let len = ((self.rate * MAX_PREDELAY_S).round() as usize + 2).max(8);
        self.pre = [vec![0.0; len], vec![0.0; len]];
        self.reset();
        self.build();
    }

    /// 把编辑器的 IN / OUT 电平通道交进来（`initialize` 里调一次）。
    pub fn set_meters(&mut self, meters: Arc<Meters>) {
        self.meters = Some(meters);
    }

    /// 忘掉预延迟线、输入历史和滤波器里的声音（就像歌曲回到开头）。
    pub fn reset(&mut self) {
        for ch in &mut self.hist {
            for s in ch.iter_mut() {
                *s = 0.0;
            }
        }
        for line in &mut self.pre {
            for s in line.iter_mut() {
                *s = 0.0;
            }
        }
        self.hist_pos = 0;
        self.pre_pos = 0;
        self.hp_x = [0.0; 2];
        self.hp_y = [0.0; 2];
        self.lp_y = [0.0; 2];
    }

    /// 新参数：夹回范围，只影响 IR 形状的那些变了才重新生成 IR。
    ///
    /// `v` 的顺序同 `lib.rs` 的 `SETTINGS`；短了就用默认值补，不会越界。
    pub fn set(&mut self, v: &[i32]) {
        let g = |k: usize, d: i32| v.get(k).copied().unwrap_or(d);
        let p = Params {
            ir: g(0, Params::DEFAULT.ir).clamp(0, IR_COUNT as i32 - 1),
            reverse: g(1, Params::DEFAULT.reverse).clamp(0, 1),
            start: g(2, Params::DEFAULT.start).clamp(0, 50),
            length: g(3, Params::DEFAULT.length).clamp(0, 100),
            stretch: g(4, Params::DEFAULT.stretch).clamp(50, 150),
            fadein: g(5, Params::DEFAULT.fadein).clamp(0, 50),
            fadeout: g(6, Params::DEFAULT.fadeout).clamp(0, 50),
            tighten: g(7, Params::DEFAULT.tighten).clamp(0, 100),
            predelay: g(8, Params::DEFAULT.predelay).clamp(0, 200),
            lowcut: g(9, Params::DEFAULT.lowcut).clamp(20, 1_000),
            hicut: g(10, Params::DEFAULT.hicut).clamp(10, 200),
            width: g(11, Params::DEFAULT.width).clamp(0, 100),
            in_width: g(12, Params::DEFAULT.in_width).clamp(0, 100),
            dry: g(13, Params::DEFAULT.dry).clamp(0, 100),
            wet: g(14, Params::DEFAULT.wet).clamp(0, 100),
        };
        // 形状参数变了才重建 IR：Pre-Delay / 滤波 / 宽度 / 干湿只是每块用的系数。
        let rebuild = p.shapes_differ(&self.p);
        self.p = p;
        if rebuild {
            self.build();
        }
    }

    /// 生成当前 IR：形状 → Stretch 时间伸缩 → Tighten → 左右微调 → 淡入 / 淡出 → 反向 → 有效区间归一化。
    ///
    /// 只在 `set` 里形状参数变化时（和 `set_sample_rate` 里）跑，用的都是栈上的定长数组，不分配。
    fn build(&mut self) {
        let p = self.p;
        let idx = p.ir.clamp(0, IR_COUNT as i32 - 1) as usize;
        let taps = ((IR_MS[idx] * 0.001 * self.rate).round() as usize).clamp(16, MAX_TAPS);

        // 一条左声道的毛坯形状。
        let mut shape = [0.0f32; MAX_TAPS];
        Self::shape(idx, taps, &mut shape);

        // Stretch：把时间轴按 100/stretch 重采样（>100% 衰减摊得更开，<100% 收得更紧）。
        let inv = 100.0 / p.stretch.clamp(50, 150) as f32;
        let mut left = [0.0f32; MAX_TAPS];
        if (inv - 1.0).abs() > 1e-4 {
            for i in 0..taps {
                let at = i as f32 * inv;
                let j = at as usize;
                if j + 1 < taps {
                    let f = at - j as f32;
                    left[i] = shape[j] * (1.0 - f) + shape[j + 1] * f;
                } else if j < taps {
                    left[i] = shape[j];
                }
            }
        } else {
            for (i, s) in left.iter_mut().enumerate().take(taps) {
                *s = shape[i];
            }
        }

        // Tighten：额外一条越来越陡的包络，把早期反射压下去（0..3 个 e 折）。
        let tighten = 3.0 * p.tighten.clamp(0, 100) as f32 * 0.01;
        if tighten > 0.0 {
            for i in 0..taps {
                let t = i as f32 / taps as f32;
                left[i] *= (-tighten * t).exp();
            }
        }

        // 右声道拿左声道的抽头微调（±7%）：形状一致、细节不同，立体声就出来了。
        let mut right = left;
        let mut jitter = Lcg::new(0x51ED_2701 ^ (idx as u32 + 1).wrapping_mul(0x0100));
        for s in right.iter_mut().take(taps) {
            *s *= 1.0 + 0.07 * jitter.unit();
        }

        // Fade In / Fade Out：首尾各给一段线性窗口（按 IR 抽头数的百分比）。
        let fin = ((p.fadein.clamp(0, 50) as f32 * 0.01) * taps as f32).round() as usize;
        if fin > 1 {
            for i in 0..fin.min(taps) {
                let g = i as f32 / fin as f32;
                left[i] *= g;
                right[i] *= g;
            }
        }
        let fout = ((p.fadeout.clamp(0, 50) as f32 * 0.01) * taps as f32).round() as usize;
        if fout > 1 {
            for i in 0..fout.min(taps) {
                let j = taps - 1 - i;
                let g = i as f32 / fout as f32;
                left[j] *= g;
                right[j] *= g;
            }
        }

        // Reverse：整条 IR 倒过来（尾巴变成开头）。
        if p.reverse != 0 {
            left[..taps].reverse();
            right[..taps].reverse();
        }

        // 有效区间：Start 从前面跳掉一段，Length 再把尾巴截短。
        let skip = (((p.start.clamp(0, 50) as f32 * 0.01) * taps as f32).round() as usize).min(taps - 1);
        let ratio = MIN_LENGTH + (1.0 - MIN_LENGTH) * (p.length.clamp(0, 100) as f64 * 0.01);
        let active = ((taps as f64 * ratio).round() as usize).clamp(1, taps - skip).max(1);
        self.skip = skip;
        self.active = active;

        // 归一化只看有效区间：Length 拧短时响度不至于忽大忽小。
        let mut energy = 0.0f64;
        for i in skip..skip + active {
            energy += f64::from(left[i]) * f64::from(left[i]);
            energy += f64::from(right[i]) * f64::from(right[i]);
        }
        let mut gain = if energy > 1e-18 { (1.0 / energy.sqrt()) as f32 } else { 0.0 };

        // 稀疏的弹簧 IR 抽头很少，归一化后单个抽头会很尖：峰值压到 0.5 以下，免得一敲就削顶。
        let mut peak = 0.0f32;
        for i in skip..skip + active {
            peak = peak.max(left[i].abs()).max(right[i].abs());
        }
        if gain > 0.0 && peak * gain > 0.5 {
            gain = 0.5 / peak;
        }

        for ch in 0..2 {
            for s in self.ir[ch].iter_mut() {
                *s = 0.0;
            }
        }
        if gain > 0.0 && gain.is_finite() {
            for i in 0..taps {
                self.ir[0][i] = left[i] * gain;
                self.ir[1][i] = right[i] * gain;
            }
        } else {
            // 理论上走不到（噪声永远有能量）：真没有就留一个直通抽头，别把 NaN 送出去。
            self.ir[0][0] = 1.0;
            self.ir[1][0] = 1.0;
            self.skip = 0;
            self.active = 1;
        }
    }

    /// 一条 IR 的「毛坯」：按种类整形，写进 `out[0..taps]`（`out` 的其余位置先清零）。
    ///
    /// 四种形状各不相同：
    /// * ROOM：短、偏暗的指数衰减噪声（小屋子）；
    /// * HALL：低频留得久的指数衰减噪声，高频随时间掉得更快（大厅）；
    /// * PLATE：密集、明亮的指数衰减，前 10% 更密（板子正面）；
    /// * SPRING：稀疏的几簇反射，簇内左右交替、带一点 chirp（弹簧的回声）。
    fn shape(idx: usize, taps: usize, out: &mut [f32; MAX_TAPS]) {
        for s in out.iter_mut() {
            *s = 0.0;
        }
        let n = taps.clamp(1, MAX_TAPS);
        match idx {
            // ROOM：低通过的噪声，尾巴偏暗。
            0 => {
                let mut rng = Lcg::new(0x1F3A_5C21);
                let mut lp = 0.0f32;
                for (i, s) in out.iter_mut().enumerate().take(n) {
                    let t = i as f32 / n as f32;
                    lp += 0.5 * (rng.unit() - lp);
                    *s = lp * (-5.5 * t).exp();
                }
            }
            // HALL：截止频率一路往下走，所以高频比低频先没；整体衰减慢。
            1 => {
                let mut rng = Lcg::new(0x2B7C_91D3);
                let mut lp = 0.0f32;
                for (i, s) in out.iter_mut().enumerate().take(n) {
                    let t = i as f32 / n as f32;
                    let a = 0.06 + 0.84 * (-3.0 * t).exp();
                    lp += a * (rng.unit() - lp);
                    *s = lp * (-2.6 * t).exp();
                }
            }
            // PLATE：只压一点低频、把差分抬起来，所以亮；前 10% 的能量再提一档。
            2 => {
                let mut rng = Lcg::new(0x3C9E_1D75);
                let mut lp = 0.0f32;
                for (i, s) in out.iter_mut().enumerate().take(n) {
                    let t = i as f32 / n as f32;
                    lp += 0.18 * (rng.unit() - lp);
                    let bright = 0.55 * rng.unit() + 0.75 * (rng.unit() - lp);
                    let env = (-4.2 * t).exp() * (1.0 + 1.5 * (-45.0 * t).exp());
                    *s = bright * env;
                }
            }
            // SPRING：只有几簇稀疏反射，簇内是一只快速衰减的振铃，频率随抽头往上爬（chirp）。
            _ => {
                let mut rng = Lcg::new(0x4D41_6E03);
                let clusters = 7usize;
                for c in 0..clusters {
                    let u = c as f32 / (clusters - 1) as f32;
                    // 位置按平方往前走：前面几簇挤，后面越拉越开。
                    let centre = ((u * u * 0.9 + 0.03) * n as f32) as usize;
                    let env = (-2.6 * u).exp();
                    let count = 6 + (c % 3) * 3;
                    let mut phase = rng.unit() * 0.5;
                    for j in 0..count {
                        let i = centre + j;
                        if i >= n {
                            break;
                        }
                        phase += 0.05 + 0.03 * c as f32 + 0.015 * j as f32;
                        let ring = (std::f32::consts::TAU * phase).sin();
                        out[i] += env * (-0.55 * j as f32).exp() * ring * (0.7 + 0.3 * rng.unit().abs());
                    }
                }
            }
        }
    }

    /// 处理一块：预延迟 → 输入宽度 → FIR 卷积 → 低切 / 高切 → 立体声宽度 → 干湿相加。
    ///
    /// Dry = 100 且 Wet = 0 时逐样点直通（连预延迟都不跑）；两路都是 0 时输出静音。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let p = self.p;
        let dry = p.dry.clamp(0, 100) as f32 * 0.01;
        let wet = p.wet.clamp(0, 100) as f32 * 0.01;
        if wet <= 0.0 && dry >= 0.999 {
            // 纯干声：输出就是输入，一个样点都不用改。
            return;
        }
        if dry <= 0.0 && wet <= 0.0 {
            for s in left[..n].iter_mut() {
                *s = 0.0;
            }
            for s in right[..n].iter_mut() {
                *s = 0.0;
            }
            return;
        }

        let taps = self.active.min(MAX_TAPS);
        let skip = self.skip.min(HIST - 1);
        let pre_len = self.pre[0].len();
        if taps == 0 || pre_len < 4 {
            return;
        }

        let rate = self.rate as f32;
        // 低切：一阶高通（DC blocker 形式）；高切：一阶低通。系数每块算一次。
        let fc_low = p.lowcut.clamp(20, 1_000) as f32;
        let fc_high = (p.hicut.clamp(10, 200) as f32) * 100.0;
        let hp_a = 1.0 / (1.0 + std::f32::consts::TAU * fc_low / rate);
        let lp_b = 1.0 - (-std::f32::consts::TAU * fc_high / rate).exp();

        let width = p.width.clamp(0, 100) as f32 * 0.01;
        let in_width = p.in_width.clamp(0, 100) as f32 * 0.01;
        let delay = (((p.predelay.clamp(0, 200) as f64) * 0.001 * self.rate).round() as usize).min(pre_len - 2);

        let mut peak_in = 0.0f32;
        let mut peak_out = 0.0f32;

        for i in 0..n {
            let l = left[i];
            let r = right[i];
            peak_in = peak_in.max(l.abs()).max(r.abs());

            // 预延迟：写当前样点，读 delay 个样点之前的那一格。
            self.pre_pos += 1;
            if self.pre_pos >= pre_len {
                self.pre_pos = 0;
            }
            self.pre[0][self.pre_pos] = l;
            self.pre[1][self.pre_pos] = r;
            let read = if self.pre_pos >= delay { self.pre_pos - delay } else { self.pre_pos + pre_len - delay };
            let xl = self.pre[0][read];
            let xr = self.pre[1][read];

            // 输入宽度：小于 100% 时把输入往中间收（单声道化），100% 原样。
            let (il, ir) = if in_width < 0.999 {
                let mid = 0.5 * (xl + xr);
                let side = 0.5 * (xl - xr) * in_width;
                (mid + side, mid - side)
            } else {
                (xl, xr)
            };

            // 输入历史：一条 2048 格的环，卷积只往回读 skip + taps 格。
            self.hist_pos = (self.hist_pos + 1) & HIST_MASK;
            self.hist[0][self.hist_pos] = il;
            self.hist[1][self.hist_pos] = ir;

            let (mut wl, mut wr) = (0.0f32, 0.0f32);
            let mut k = self.hist_pos.wrapping_add(HIST - skip) & HIST_MASK;
            for t in 0..taps {
                // 有效区间是 IR 的 skip..skip + taps（Start 跳掉的那段不参与卷积）。
                let h = skip + t;
                wl += self.ir[0][h] * self.hist[0][k];
                wr += self.ir[1][h] * self.hist[1][k];
                k = k.wrapping_add(HIST - 1) & HIST_MASK;
            }
            // 归一化过的 IR 不该出界；真出界（非有限值）就只送干声，别把 NaN 灌进宿主。
            let mut wl = if wl.is_finite() { wl } else { 0.0 };
            let mut wr = if wr.is_finite() { wr } else { 0.0 };

            // 低切（一阶高通）→ 高切（一阶低通），两条声道各一套状态。
            let yl = hp_a * (self.hp_y[0] + wl - self.hp_x[0]);
            self.hp_x[0] = wl;
            self.hp_y[0] = if yl.abs() < 1e-30 { 0.0 } else { yl };
            wl = self.hp_y[0];
            let yr = hp_a * (self.hp_y[1] + wr - self.hp_x[1]);
            self.hp_x[1] = wr;
            self.hp_y[1] = if yr.abs() < 1e-30 { 0.0 } else { yr };
            wr = self.hp_y[1];

            self.lp_y[0] += lp_b * (wl - self.lp_y[0]);
            if self.lp_y[0].abs() < 1e-30 {
                self.lp_y[0] = 0.0;
            }
            wl = self.lp_y[0];
            self.lp_y[1] += lp_b * (wr - self.lp_y[1]);
            if self.lp_y[1].abs() < 1e-30 {
                self.lp_y[1] = 0.0;
            }
            wr = self.lp_y[1];

            // 立体声宽度：M/S 里把 side 缩放（0% = 单声道，100% = 原样）。
            if width < 0.999 {
                let mid = 0.5 * (wl + wr);
                let side = 0.5 * (wl - wr) * width;
                wl = mid + side;
                wr = mid - side;
            }

            let ol = dry * l + wet * wl;
            let or = dry * r + wet * wr;
            left[i] = ol;
            right[i] = or;
            peak_out = peak_out.max(ol.abs()).max(or.abs());
        }

        // 编辑器上的 IN / OUT 表：这一块的峰值（dBFS，静音记 -90）。
        if let Some(m) = &self.meters {
            let db = |x: f32| (20.0 * x.max(1e-9).log10()).max(SILENT_DB);
            m.set(0.0, db(peak_in), db(peak_out));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一段确定性的测试信号。
    fn noise(len: usize, seed: u32) -> Vec<f32> {
        let mut rng = Lcg::new(seed);
        (0..len).map(|_| rng.unit()).collect()
    }

    /// 纯干声逐样点直通：输出和输入一模一样（一个 bit 都不差），也不该被预延迟推后。
    #[test]
    fn full_dry_passes_the_input_through() {
        let mut c = Convolver::new(48_000.0);
        let input = noise(512, 0xA11C_E001);
        let (mut l, mut r) = (input.clone(), input.clone());
        // dry 100 / wet 0
        c.set(&[1, 0, 0, 100, 100, 4, 0, 35, 60, 20, 200, 100, 100, 100, 0]);
        c.process(&mut l, &mut r);
        assert_eq!(l, input, "纯干声时左声道必须原样直通");
        assert_eq!(r, input, "纯干声时右声道必须原样直通");

        // 换个 IR / 更长的预延迟也一样。
        let (mut l, mut r) = (input.clone(), input.clone());
        c.set(&[3, 1, 30, 20, 150, 30, 30, 100, 200, 1000, 10, 0, 0, 100, 0]);
        c.process(&mut l, &mut r);
        assert_eq!(l, input);
        assert_eq!(r, input);
    }

    /// 归一化后的 IR 挨一个脉冲：前面有能量，尾巴也还有能量，而且都有限、不削顶。
    #[test]
    fn an_impulse_leaves_a_finite_tail() {
        let mut c = Convolver::new(48_000.0);
        let len = 2048;
        let mut l = vec![0.0f32; len];
        let mut r = vec![0.0f32; len];
        l[0] = 1.0;
        r[0] = 1.0;
        c.set(&[1, 0, 0, 100, 100, 4, 0, 35, 0, 20, 200, 100, 100, 0, 100]);
        c.process(&mut l, &mut r);

        assert!(l.iter().chain(r.iter()).all(|s| s.is_finite()), "脉冲响应里有非有限值");
        let front: f32 = l[..512].iter().map(|s| s * s).sum();
        assert!(front > 0.0, "脉冲打进去应该马上有声音");
        let tail: f32 = l[768..1024].iter().map(|s| s * s).sum::<f32>()
            + r[768..1024].iter().map(|s| s * s).sum::<f32>();
        assert!(tail > 1e-9, "IR 归一化后应该有尾巴，实际尾巴能量只有 {tail}");
        let peak = l[..1024].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak <= 0.5001, "归一化后峰值应该 ≤ 0.5，实际 {peak}");
    }

    /// 四种 IR 输出都有限，也都不该静音；越界参数只夹取，不 panic；预延迟真把湿声推后了；
    /// 宽度 0 时湿声是单声道，低切把直流挡住。
    #[test]
    fn every_ir_outputs_finite_sound() {
        for ir in 0..IR_COUNT as i32 {
            let mut c = Convolver::new(48_000.0);
            let mut total = 0.0f32;
            for block in 0..12 {
                let input = noise(1024, 0xB0B0_0000 + ir as u32 * 8 + block);
                let (mut l, mut r) = (input.clone(), input.clone());
                // 故意给越界的参数：DSP 应该夹回范围而不是崩。
                c.set(&[
                    ir,
                    if ir % 2 == 0 { 5 } else { -5 },
                    -40,
                    if ir == 2 { 999 } else { -5 },
                    900,
                    -3,
                    300,
                    250,
                    999,
                    5000,
                    9999,
                    300,
                    -20,
                    400,
                    400,
                ]);
                c.process(&mut l, &mut r);
                for (&a, &b) in l.iter().zip(r.iter()) {
                    assert!(a.is_finite() && b.is_finite(), "IR {ir} 输出了非有限值");
                    assert!(a.abs() < 64.0 && b.abs() < 64.0, "IR {ir} 输出大得离谱：{a} / {b}");
                }
                total += l.iter().map(|s| s * s).sum::<f32>();
            }
            assert!(total > 0.0, "IR {ir} 什么都没输出");
        }

        // 预延迟 200 ms：湿声的前 9000 个样点必须是静音（wet = 100，干声不进输出），之后才出声。
        let mut c = Convolver::new(48_000.0);
        c.set(&[0, 0, 0, 100, 100, 0, 0, 0, 200, 20, 200, 100, 100, 0, 100]);
        let mut l = vec![1.0f32; 11_000];
        let mut r = vec![1.0f32; 11_000];
        c.process(&mut l, &mut r);
        assert!(l[..9_000].iter().all(|s| *s == 0.0), "预延迟期间湿声应该是静音");
        assert!(l[10_000..].iter().any(|s| s.abs() > 0.0), "预延迟之后应该出声");

        // 宽度 0：湿声左右完全一样（单声道）。
        let mut c = Convolver::new(48_000.0);
        c.set(&[1, 0, 0, 100, 100, 0, 0, 0, 0, 20, 200, 0, 100, 0, 100]);
        let input = noise(1024, 0x5EED_0001);
        let (mut pl, mut pr) = (noise(512, 0x11), noise(512, 0x22));
        c.process(&mut pl, &mut pr);
        let (mut l, mut r) = (input.clone(), input.clone());
        c.process(&mut l, &mut r);
        for (a, b) in l.iter().zip(r.iter()) {
            assert!((a - b).abs() < 1e-6, "宽度 0 时左右应该一样：{a} / {b}");
        }

        // 低切 1 kHz 挡住直流：一直喂 1.0，湿声应该收敛到 0 附近。
        let mut c = Convolver::new(48_000.0);
        c.set(&[0, 0, 0, 100, 100, 0, 0, 0, 0, 1000, 200, 100, 100, 0, 100]);
        let mut l = vec![1.0f32; 8192];
        let mut r = vec![1.0f32; 8192];
        c.process(&mut l, &mut r);
        let dc: f32 = l[7000..].iter().sum::<f32>() / 1192.0;
        assert!(dc.abs() < 0.01, "低切之后的直流应该接近 0，实际 {dc}");

        // 采样率 0 / NaN 退回 48 kHz，不 panic；reset 之后还能继续跑。
        let mut c = Convolver::new(0.0);
        c.set_sample_rate(f64::NAN);
        let input = noise(256, 0x0BAD_1DEA);
        let (mut l, mut r) = (input.clone(), input.clone());
        c.process(&mut l, &mut r);
        c.reset();
        let (mut l, mut r) = (input.clone(), input.clone());
        c.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|s| s.is_finite()));
    }

    /// 形状参数真的改变 IR：Reverse 把尾巴挪到开头，Length 拧短把有效抽头截短。
    #[test]
    fn shaping_parameters_change_the_ir() {
        // 同一组形状参数、只在 Reverse 上不同：倒过来之后开头那段应该更轻、结尾那段更响。
        let energy = |reverse: i32, from: usize, to: usize| -> f32 {
            let mut c = Convolver::new(48_000.0);
            c.set(&[1, reverse, 0, 100, 100, 0, 0, 0, 0, 20, 200, 100, 100, 0, 100]);
            let mut l = vec![0.0f32; 1024];
            let mut r = vec![0.0f32; 1024];
            l[0] = 1.0;
            r[0] = 1.0;
            c.process(&mut l, &mut r);
            l[from..to].iter().map(|s| s * s).sum()
        };
        assert!(energy(1, 60, 260) < energy(0, 60, 260), "Reverse 之后开头应该更轻");
        assert!(energy(1, 700, 900) > energy(0, 700, 900), "Reverse 之后结尾应该更响");

        // Length 20%：有效抽头只剩两成，800 抽头之后不该再有尾巴。
        let mut c = Convolver::new(48_000.0);
        c.set(&[1, 0, 0, 20, 100, 0, 0, 0, 0, 20, 200, 100, 100, 0, 100]);
        let mut l = vec![0.0f32; 2048];
        let mut r = vec![0.0f32; 2048];
        l[0] = 1.0;
        r[0] = 1.0;
        c.process(&mut l, &mut r);
        let tail: f32 = l[800..].iter().map(|s| s * s).sum();
        assert!(tail < 1e-4, "Length 20% 时 800 抽头之后应该没声音，实际 {tail}");
    }
}
