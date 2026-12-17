//! 限幅器的 DSP：峰值检测、包络跟随、增益衰减与前视（lookahead）延迟。
//!
//! 信号流：输入 → 峰值检测（左右取大）→ 包络跟随（attack 极快，release 可调，峰值保持
//! 前视那么久）→ dB 域的增益衰减；同时干声进环形缓冲延迟 lookahead 毫秒。延迟后的样点
//! 乘上算好的增益，于是检测总是“先看到”峰值再压，过冲被提前压住。
//!
//! 内部状态用 f64，进出都是 f32；没有 unsafe，也不依赖 `ds-dsp`。

/// 前视时间的上限（毫秒），也是延迟线的容量。
pub const MAX_LOOKAHEAD_MS: f64 = 50.0;

/// attack 时间常数（毫秒）：极快，但不用单样点跳变，免得咔哒。
const ATTACK_MS: f64 = 0.1;

/// 包络的底：算 dB 时避免 log10(0)。
const FLOOR: f64 = 1e-9;

/// 最大衰减量（dB）。
const MAX_REDUCTION_DB: f64 = 60.0;

/// 立体声联动的峰值限幅器。
#[derive(Clone, Debug)]
pub struct Limiter {
    rate: f64,
    /// 包络上升时的系数（attack）。
    atk: f64,
    /// 左右声道的环形延迟线，长度都是 `cap`。
    dl: Vec<f32>,
    dr: Vec<f32>,
    cap: usize,
    pos: usize,
    /// 峰值包络（线性）。
    env: f64,
    /// 峰值保持：还剩多少样点不释放（前视长度 + attack 长度）。
    hold: usize,
}

impl Default for Limiter {
    fn default() -> Self {
        let mut s = Self {
            rate: 48_000.0,
            atk: 0.0,
            dl: Vec::new(),
            dr: Vec::new(),
            cap: 0,
            pos: 0,
            env: 0.0,
            hold: 0,
        };
        s.set_sample_rate(48_000.0);
        s
    }
}

impl Limiter {
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = rate.max(1.0);
        self.atk = (-1.0 / (ATTACK_MS * 0.001 * self.rate).max(1.0)).exp();
        self.cap = (MAX_LOOKAHEAD_MS * 0.001 * self.rate).ceil() as usize + 2;
        self.dl = vec![0.0; self.cap];
        self.dr = vec![0.0; self.cap];
        self.reset();
    }

    /// 丢掉延迟线里的东西和包络，像一首歌的开头。
    pub fn reset(&mut self) {
        self.dl.iter_mut().for_each(|x| *x = 0.0);
        self.dr.iter_mut().for_each(|x| *x = 0.0);
        self.pos = 0;
        self.env = 0.0;
        self.hold = 0;
    }

    /// `ceiling_db` 输出上限（≤ 0 dB），`release_ms` 10..2000，`lookahead_ms` 0..50，
    /// `attack_ms` 0.1..10，`mix` 0..1。
    pub fn process(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        ceiling_db: f64,
        release_ms: f64,
        lookahead_ms: f64,
        attack_ms: f64,
        mix: f64,
    ) {
        let n = l.len().min(r.len());
        let ceiling_db = ceiling_db.clamp(-240.0, 0.0);
        let atk_ms = attack_ms.clamp(0.1, 10.0);
        let atk = (-1.0 / (atk_ms * 0.001 * self.rate).max(1.0)).exp();
        let rel = (-1.0 / (release_ms.clamp(10.0, 2000.0) * 0.001 * self.rate).max(1.0)).exp();
        // 前视：干声推迟这么多样点
        let delay = ((lookahead_ms.clamp(0.0, MAX_LOOKAHEAD_MS) * 0.001 * self.rate).round()
            as usize)
            .min(self.cap - 1);
        // 峰值保持：等延迟的样点到了才允许释放，否则 release 比前视还短时会把还没到的峰值放过
        let hold = delay + (atk_ms * 0.001 * self.rate).ceil() as usize + 1;
        let mix = mix.clamp(0.0, 1.0);
        let dry = 1.0 - mix;
        // 上限的线性值：湿声道最后再钳一次，保证是砖墙
        let ceil = 10f64.powf(ceiling_db / 20.0);
        for i in 0..n {
            let peak = (l[i].abs() as f64).max(r[i].abs() as f64);
            let coef = if peak > self.env {
                // 峰值来了：按 attack 追，并重新开始保持
                self.hold = hold;
                atk
            } else if self.hold > 0 {
                // 保持期：包络冻结，不动
                self.hold -= 1;
                1.0
            } else {
                rel
            };
            self.env = peak + (self.env - peak) * coef;
            // 目标衰减（dB）：包络超出上限多少就压多少
            let env_db = 20.0 * self.env.max(FLOOR).log10();
            let reduction = (env_db - ceiling_db).clamp(0.0, MAX_REDUCTION_DB);
            let gain = 10f64.powf(-reduction / 20.0);
            // 干声进延迟线，再读回 delay 个样点之前的它（delay = 0 时读到的就是刚写进去的当前样点）
            self.dl[self.pos] = l[i];
            self.dr[self.pos] = r[i];
            let idx = (self.pos + self.cap - delay) % self.cap;
            let (xl, xr) = (self.dl[idx] as f64, self.dr[idx] as f64);
            self.pos = (self.pos + 1) % self.cap;
            // 干湿混合在同一个延迟时间上做，避免梳状滤波；湿声道再钳一次，包络还没跟上时也绝不越过上限
            let wet_l = (xl * gain).clamp(-ceil, ceil);
            let wet_r = (xr * gain).clamp(-ceil, ceil);
            l[i] = (xl * dry + wet_l * mix) as f32;
            r[i] = (xr * dry + wet_r * mix) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段正弦，左右相同。
    fn sine(hz: f64, amp: f64, n: usize) -> (Vec<f32>, Vec<f32>) {
        let phase = std::f64::consts::TAU * hz / RATE;
        let x: Vec<f32> = (0..n).map(|i| (amp * (phase * i as f64).sin()) as f32).collect();
        (x.clone(), x)
    }

    /// 按 480 样点一块处理，模拟宿主的分块调用。
    fn run(lim: &mut Limiter, l: &mut [f32], r: &mut [f32], ceiling_db: f64, release_ms: f64, lookahead_ms: f64) {
        for (bl, br) in l.chunks_mut(480).zip(r.chunks_mut(480)) {
            lim.process(bl, br, ceiling_db, release_ms, lookahead_ms, 0.1, 1.0);
        }
    }

    #[test]
    fn a_sine_over_the_ceiling_is_held_near_it() {
        // 1 kHz、0.5 幅度（约 -6 dBFS），上限 -12 dB：输出峰值应贴在 0.2512 附近
        let n = 48_000;
        let (mut l, mut r) = sine(1_000.0, 0.5, n);
        let mut lim = Limiter::default();
        lim.set_sample_rate(RATE);
        run(&mut lim, &mut l, &mut r, -12.0, 100.0, 5.0);

        let peak = l[n / 2..].iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        let want = 10f32.powf(-12.0 / 20.0); // ≈ 0.2512
        assert!(
            (peak / want - 1.0).abs() < 0.02,
            "峰值 {peak}，期望接近 {want}"
        );
    }

    #[test]
    fn a_signal_under_the_ceiling_passes_unchanged() {
        // 0.1 幅度（约 -20 dBFS），上限 -6 dB：一点都不该压
        let n = 12_000;
        let (mut l, mut r) = sine(440.0, 0.1, n);
        let dry = l.clone();
        let mut lim = Limiter::default();
        lim.set_sample_rate(RATE);
        run(&mut lim, &mut l, &mut r, -6.0, 100.0, 0.0);

        for (i, (&a, &b)) in l.iter().zip(dry.iter()).enumerate() {
            assert!((a - b).abs() < 1e-6, "样点 {i}：{a} 应等于 {b}");
        }
    }

    #[test]
    fn the_lookahead_delays_the_signal_and_still_catches_the_peak() {
        // 前视 50 ms、释放 10 ms（比前视还短）：峰值保持必须等峰值真的到达输出
        let n = 48_000;
        let lookahead_ms = 50.0;
        let (mut l, mut r) = sine(1_000.0, 0.5, n);
        let mut lim = Limiter::default();
        lim.set_sample_rate(RATE);
        run(&mut lim, &mut l, &mut r, -12.0, 10.0, lookahead_ms);

        // 干声被推迟了：开头 delay 个样点还是延迟线里的静音
        let delay = (lookahead_ms * 0.001 * RATE).round() as usize;
        assert!(
            l[..delay].iter().all(|&x| x == 0.0),
            "前视没有把干声推迟 {delay} 个样点"
        );

        let peak = l[n / 2..].iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        let want = 10f32.powf(-12.0 / 20.0);
        assert!(peak <= want * 1.02, "峰值 {peak} 超过了上限 {want}");
        assert!(peak >= want * 0.8, "峰值 {peak} 压得太狠，限幅器没跟上");
    }
}
