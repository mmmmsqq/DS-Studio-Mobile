//! Hit Repeater 的 DSP：录一段输入 → 把这一段循环 N 遍 → 再录下一段，一直这样下去。
//!
//! 状态机只有两态：
//!
//! ```text
//! Capture ──(缓冲写满 length ms)──▶ Loop ×repeats ──(放完 repeats 遍)──▶ Capture …
//! ```
//!
//! * **Capture**：把输入写进本声道的缓冲，湿声就是输入本身（所以 `mix = 0` 时输出与输入逐样点相同）；
//! * **Loop ×N**：把缓冲放出来，第一遍从缓冲开头放满一整段，之后每一遍从淡化长度的位置接着放；
//! * 放完 N 遍又回到 **Capture**，上一段缓冲被新的一段覆盖，如此往复。
//!
//! 接缝交叉淡化：段长 `L`、淡化长度 `F = round(L × smooth / 200)`（`smooth` 是 0..100 %，最多半段），
//! 每一遍最后 `F` 个样点从段尾线性过渡到段头（权重从 0 涨到 1），下一遍从 `F` 处接着读，于是
//! 「段尾 → 段头」在两遍之间是连续的，不会有咔哒声；代价是循环周期变成 `L - F`。
//! `smooth = 0` 时 `F = 0`，接缝是硬切，周期正好是 `L` 个样点。
//!
//! 输出 = 干声 × (1 - mix) + 湿声 × mix。每个声道一条按 1 秒分配的缓冲，立体声各自独立、
//! 互不影响；内部全程 f64，进出才是 f32。`process` 里不分配、不 `unwrap`、没有会 panic 的
//! 除法；采样率不是正数时按 48 kHz，参数进 DSP 后先夹回范围。

/// 采样率不是正数（或不是有限数）时的退路。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率上限：再高也不会用到，止住一条离谱的分配。
const MAX_RATE: f64 = 768_000.0;

/// Length 的默认值（毫秒）：参数不是有限数时用它。
const DEFAULT_MS: f64 = 125.0;

/// 夹取一个参数：有限数夹到 `lo..=hi`，NaN / inf 用 `fallback`。
fn sane(x: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if x.is_finite() { x.clamp(lo, hi) } else { fallback }
}

/// 采样率不是正数时的退路。
fn sane_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate.min(MAX_RATE) } else { FALLBACK_RATE }
}

/// 敲击重复器：左右各一条 1 秒长的缓冲，采集与循环共用，两态来回切。
#[derive(Clone, Debug)]
pub struct HitRepeater {
    rate: f64,
    /// 缓冲容量：1 秒的样点数。
    cap: usize,
    buf_l: Vec<f64>,
    buf_r: Vec<f64>,
    /// 这一段的长度（样点）：采集开始时定下，段内不再改。
    len: usize,
    /// 接缝交叉淡化的长度（样点）：同 `len`，采集开始时定下。
    fade: usize,
    /// 采集时的写入下标 / 循环时的读出下标。
    pos: usize,
    /// 正在采集（否则在循环）。
    capturing: bool,
    /// 这一轮还剩几遍循环。
    passes: i32,
}

impl HitRepeater {
    /// 按 1 秒分配两条缓冲，先进入采集。
    pub fn new(rate: f64) -> Self {
        let rate = sane_rate(rate);
        let cap = (rate.ceil() as usize).max(1);
        Self {
            rate,
            cap,
            buf_l: vec![0.0; cap],
            buf_r: vec![0.0; cap],
            len: 1,
            fade: 0,
            pos: 0,
            capturing: true,
            passes: 0,
        }
    }

    /// 换采样率：缓冲只增不减（换到更高采样率时才重新分配，且不在 `process` 里做）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sane_rate(rate);
        self.cap = (self.rate.ceil() as usize).max(1);
        if self.buf_l.len() < self.cap {
            self.buf_l.resize(self.cap, 0.0);
            self.buf_r.resize(self.cap, 0.0);
        }
        self.reset();
    }

    /// 忘掉手上的缓冲，回到「下一块样点开始新的一段」。
    pub fn reset(&mut self) {
        self.pos = 0;
        self.capturing = true;
        self.passes = 0;
        self.len = 1;
        self.fade = 0;
    }

    /// `length_ms` 每段的长度（毫秒，20..500），`repeats` 循环遍数（1..8），`smooth` 接缝交叉淡化
    /// （0..100 %），`mix` 干湿比（0..1）。
    ///
    /// `length_ms` / `smooth` / `repeats` 在每一段采集的开头读一次：一段放到一半改参数，改的是
    /// 下一段，不会把当前这段的长度拧断。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        length_ms: f64,
        repeats: i32,
        smooth: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        let cap = self.cap.min(self.buf_l.len()).min(self.buf_r.len());
        if n == 0 || cap == 0 {
            return;
        }
        let length_ms = sane(length_ms, 20.0, 500.0, DEFAULT_MS);
        let smooth = sane(smooth, 0.0, 100.0, 0.0);
        let mix = sane(mix, 0.0, 1.0, 0.0);
        let repeats = repeats.clamp(1, 8);
        let dry = 1.0 - mix;

        for i in 0..n {
            let dl = left[i] as f64;
            let dr = right[i] as f64;
            let (wl, wr) = if self.capturing {
                // 一段的开头：按当前的 Length / Smooth 定下段长与淡化长度。
                if self.pos == 0 {
                    let len = ((length_ms * 0.001 * self.rate).round() as usize).clamp(1, cap);
                    self.fade = ((len as f64 * smooth * 0.5 / 100.0).round() as usize).min(len / 2);
                    self.len = len;
                    self.passes = repeats;
                }
                let w = self.pos.min(cap - 1);
                self.buf_l[w] = dl;
                self.buf_r[w] = dr;
                self.pos += 1;
                if self.pos >= self.len {
                    // 缓冲写满：从下一块样点开始循环。
                    self.pos = 0;
                    self.capturing = false;
                }
                (dl, dr)
            } else {
                let idx = self.pos.min(cap - 1);
                let mut sl = self.buf_l[idx];
                let mut sr = self.buf_r[idx];
                // 接缝交叉淡化：最后 fade 个样点从段尾线性过渡到段头。
                if self.fade > 0 && idx >= self.len - self.fade {
                    let j = idx - (self.len - self.fade);
                    let t = if self.fade > 1 { j as f64 / (self.fade - 1) as f64 } else { 1.0 };
                    let j = j.min(cap - 1);
                    sl = sl * (1.0 - t) + self.buf_l[j] * t;
                    sr = sr * (1.0 - t) + self.buf_r[j] * t;
                }
                self.pos += 1;
                if self.pos >= self.len {
                    // 一遍放完：还有下一遍就从淡化长度处接着放，否则回到采集。
                    self.passes -= 1;
                    if self.passes <= 0 {
                        self.capturing = true;
                        self.pos = 0;
                    } else {
                        self.pos = self.fade;
                    }
                }
                (sl, sr)
            };
            left[i] = (dry * dl + mix * wl) as f32;
            right[i] = (dry * dr + mix * wr) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;
    /// 测试用的段长：20 ms = 960 个样点。
    const LEN_MS: f64 = 20.0;
    const LEN: usize = 960;

    /// 一段正弦，左右相同。
    fn tone(hz: f64, amp: f64, n: usize) -> (Vec<f32>, Vec<f32>) {
        let step = std::f64::consts::TAU * hz / RATE;
        let x: Vec<f32> = (0..n).map(|i| (amp * (step * i as f64).sin()) as f32).collect();
        (x.clone(), x)
    }

    /// 按 480 样点一块处理，模拟宿主的分块调用。
    fn run(h: &mut HitRepeater, l: &mut [f32], r: &mut [f32], length_ms: f64, repeats: i32, smooth: f64, mix: f64) {
        for (bl, br) in l.chunks_mut(480).zip(r.chunks_mut(480)) {
            h.process(bl, br, length_ms, repeats, smooth, mix);
        }
    }

    /// mix = 0 时不管状态机走到哪一步，输出都必须逐样点等于输入。
    #[test]
    fn mix_at_zero_is_a_bypass() {
        let mut h = HitRepeater::new(RATE);
        let n = 24_000;
        let (mut l, mut r) = tone(110.0, 0.6, n);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        // 80 ms 一段、循环 8 遍：跑到循环里也不该改一个样点。
        run(&mut h, &mut l, &mut r, 80.0, 8, 70.0, 0.0);
        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }

    /// 采集正好 `length` 个样点，然后每遍循环原样重复这一段；放完 `repeats` 遍回去重新采集。
    #[test]
    fn a_cycle_captures_its_length_then_loops_it() {
        let mut h = HitRepeater::new(RATE);
        // 采集段：从 -0.5 到 +0.5 的斜坡，每遍输出的形状都认得出来。
        let seg: Vec<f32> = (0..LEN).map(|i| -0.5 + i as f32 / (LEN - 1) as f32).collect();
        // smooth = 0：接缝不淡化，循环周期正好是段长 LEN。
        let (mut l, mut r) = (seg.clone(), seg.clone());
        run(&mut h, &mut l, &mut r, LEN_MS, 3, 0.0, 1.0);
        assert_eq!(l, seg, "采集时湿声就是输入");

        // 三遍循环：每遍都是一模一样的 LEN 个样点。
        for pass in 0..3 {
            let mut l = vec![0.0f32; LEN];
            let mut r = vec![0.0f32; LEN];
            run(&mut h, &mut l, &mut r, LEN_MS, 3, 0.0, 1.0);
            assert_eq!(l, seg, "第 {pass} 遍左声道");
            assert_eq!(r, seg, "第 {pass} 遍右声道");
        }

        // 三遍放完，回到采集：新输入原样出来，旧的循环段不再重放。
        let mut l = vec![0.42f32; LEN];
        let mut r = vec![0.42f32; LEN];
        run(&mut h, &mut l, &mut r, LEN_MS, 3, 0.0, 1.0);
        assert!(l.iter().all(|&s| s == 0.42), "应当重新采集");
        assert!(r.iter().all(|&s| s == 0.42), "应当重新采集");
    }

    /// 接缝交叉淡化：段尾 +0.5 直接接段头 -0.5 的斜坡，硬切会跳 1.0，淡化之后接缝两边是连续的；
    /// 输出全程有限、不超出 ±1。
    #[test]
    fn the_seam_crossfades_without_a_click() {
        let seg: Vec<f32> = (0..LEN).map(|i| -0.5 + i as f32 / (LEN - 1) as f32).collect();

        // 淡化：50 % → 段长的四分之一 = 240 个样点。
        let fade = ((LEN as f64 * 50.0 * 0.5 / 100.0).round() as usize).min(LEN / 2);
        assert_eq!(fade, 240);
        let mut h = HitRepeater::new(RATE);
        let (mut l, mut r) = (seg.clone(), seg.clone());
        run(&mut h, &mut l, &mut r, LEN_MS, 2, 50.0, 1.0);

        // 两遍循环：第一遍 LEN 个样点，第二遍从 fade 处接着放，共 LEN - fade 个。
        let mut out_l = vec![0.0f32; LEN + (LEN - fade)];
        let mut out_r = vec![0.0f32; LEN + (LEN - fade)];
        run(&mut h, &mut out_l, &mut out_r, LEN_MS, 2, 50.0, 1.0);

        for (&a, &b) in out_l.iter().zip(&out_r) {
            assert!(a.is_finite() && a.abs() <= 1.0, "左声道越界：{a}");
            assert!(b.is_finite() && b.abs() <= 1.0, "右声道越界：{b}");
        }
        // 接缝两边连续（硬切在同一个位置会跳将近 1.0）。
        let seam = LEN;
        let jump = (out_l[seam] - out_l[seam - 1]).abs();
        assert!(jump < 0.01, "淡化的接缝跳变 {jump} 太大");
        // 整段循环里没有一步大跳（斜坡本身的步长只有 1/959）。
        let biggest = out_l.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(biggest < 0.02, "循环里出现爆音：{biggest}");

        // 对照：同一段硬切（smooth = 0），接缝处确实跳了将近 1.0。
        let mut hard = HitRepeater::new(RATE);
        let (mut l, mut r) = (seg.clone(), seg.clone());
        run(&mut hard, &mut l, &mut r, LEN_MS, 2, 0.0, 1.0);
        let mut hard_l = vec![0.0f32; LEN * 2];
        let mut hard_r = vec![0.0f32; LEN * 2];
        run(&mut hard, &mut hard_l, &mut hard_r, LEN_MS, 2, 0.0, 1.0);
        let hard_jump = (hard_l[seam] - hard_l[seam - 1]).abs();
        assert!(hard_jump > 0.9, "硬切的接缝应跳近 1.0（{hard_jump}）");
        assert!(jump < hard_jump * 0.05, "淡化没有起作用：{jump} vs {hard_jump}");
    }
}
