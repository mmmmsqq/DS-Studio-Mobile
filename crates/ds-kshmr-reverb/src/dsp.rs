//! Gated reverb 的 DSP：Freeverb 式的 4 梳状 + 2 全通，加上预延迟、扩散、房间尺寸、调制、去齿、门限、闪避与
//! 反向包络。
//!
//! 信号流（每声道）：干声 → 预延迟 → 去齿（高频动态压低）→ 4 个并联梳状（反馈量由 LENGTH 决定，延迟由 SIZE
//! 与 OCTAVE 缩放、由 MOD DEPTH / MOD SPEED 调制）→ 2 个串联全通（系数由 DIFFUSION 决定）→ 湿声低通 →
//! 宽度（M/S）→ 门限 × 闪避 × 淡入 × 反向包络 → 和干声按 MIX 混合。
//!
//! * **LENGTH**：梳状的 T60（0.20..5.00 s）。反馈量按 `10^(-3·d/T60)` 算，d 是这个梳状的延迟秒数；
//! * **SIZE**：0.25..2.00 倍，乘在梳状的延迟上（房间大小），缓冲区按最大倍数一次分配好；
//! * **DIFFUSION**：全通的系数 0.20..0.85，越大尾巴越碎、越没有金属味；
//! * **PRE-DELAY**：0..250 ms 的湿声预延迟，门限仍然听干声，所以尾巴可以「晚一点」才开始；
//! * **MOD DEPTH / SPEED**：一个正弦 LFO（0.05..2.00 Hz）调制梳状的读取位置，最深 3 ms；
//! * **DE-ESSER**：把 3.5 kHz 以上的部分单独检波，过线就压掉最多约 16 dB，只作用于送进混响的信号；
//! * **DUCK / RANGE**：输入越大湿声越小。`range` 是闪避的满量程（dB），`duck` 是下压到这个量程的百分之几，
//!   所以 `duck = 100`、`range = 12` 就是压 12 dB；压下快（6 ms 固定）、放开慢，放开的时间常数是 `duck_rel_ms`；
//! * **GATE / GATE REL**：输入包络一过触发线就把「还开着」的计时器重置成 `gate_ms`；计时器走完之后门限增益按
//!   指数衰减，30 dB 用掉 `gate_rel_ms`——尾巴不是自然拖没的，是被「啪」一下切掉的；
//! * **SOFT TRANSIENT**：门限重新打开时不是一步跳到 1，而是一个 `soft_ms` 的一阶淡入（0 = 原来的硬开关）：
//!   切掉的尾巴开头就有个软一点的角，鼓皮上的「哒」少一点；
//! * **FADE-IN DUCK / FADE REL**：每次门限重新打开时湿声先按 `fade_in` % 压掉，再用 `fade_rel_ms` 淡回来——
//!   湿声从前面「涌」出来，而不是原样贴着干声进来；
//! * **REVERSE / ATTACK**：0..100 的反向量。门限开着的那段里，湿声增益从 `1 - reverse` 按 `attack_ms` 的指数
//!   升到 1：反向拉满时先弱后强，到门限再被切掉，就是反向混响那种「先吸气、再断掉」的形状；
//! * **OCTAVE**：-1 / 0 / +1，把 4 个梳状的延迟整体乘 2 / 1 / 0.5 —— 梳状共振的频率跟着降 / 升一个八度，尾巴
//!   的房间音高就换了个八度（缓冲按最长的那一档一次分配好）。
//!
//! 状态全是 f64；缓冲只在 [`GatedReverb::new`] / [`GatedReverb::set_sample_rate`] 里分配，
//! [`GatedReverb::process`] 不分配、不加锁，没有 unwrap / panic。采样率不像话（0、负数、NaN）时按 48 kHz 算。

/// 四个梳状滤波器的延迟（44.1 kHz 下的样点数），彼此不太成整数比，免得一起共振。
const COMB_TUNING: [usize; 4] = [1116, 1188, 1277, 1422];

/// 两个全通滤波器的延迟（44.1 kHz 下的样点数）。
const AP_TUNING: [usize; 2] = [556, 441];

/// 右声道比左声道多这么多样点：湿声才有左右分开的立体声宽度。
const SPREAD: f64 = 23.0;

/// 缓冲长度按这个采样率算，别的采样率按比例缩放。
const BASE_RATE: f64 = 44_100.0;

/// 不认识的采样率（0 / 负数 / NaN）一律按它算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率的上限，防呆：再高就按它算。
const MAX_RATE: f64 = 384_000.0;

/// SIZE 的最大倍数：缓冲区按它分配，处理时再按当前 SIZE 缩短。
const MAX_SIZE: f64 = 2.0;

/// OCTAVE 最低那一档把梳状的延迟再乘 2：缓冲按 `MAX_SIZE * OCT_MAX` 一次分配好。
const OCT_MAX: f64 = 2.0;

/// 调制的最深偏移（毫秒）：MOD DEPTH 拉满时读取位置前后摆这么多。
const MOD_MAX_MS: f64 = 3.0;

/// 预延迟的上限（毫秒）：参数最大 250，缓冲多留一点。
const MAX_PREDELAY_MS: f64 = 260.0;

/// 门限的触发线（线性幅度，约 -46 dBFS）。
const TRIGGER: f64 = 0.005;

/// 输入包络的时间常数（毫秒）：起音快，回落也快——门限才能在 gate_ms 之后准时开始关，
/// 又不至于被一两个过零点就松开。
const ENV_ATTACK_MS: f64 = 1.0;
const ENV_RELEASE_MS: f64 = 10.0;

/// 门限关掉时按多少 dB 算「关死」。
const CHOP_DB: f64 = 30.0;

/// 20 / ln(10)：指数衰减的幅度换成 dB 的系数（dB = 8.686 · t / tau）。
const DB_PER_TAU: f64 = 8.685_889;

/// 侧链闪避满深度时的参考输入幅度：到这个幅度就压到底。
const DUCK_REF: f64 = 0.5;

/// 侧链闪避增益的压下时间（毫秒）：放开的时间常数由 DUCK REL 参数给。
const DUCK_ATTACK_MS: f64 = 6.0;

/// 梳状阻尼：固定的 15 %，只吃掉一点高音，免得尾巴太亮。
const DAMP: f64 = 0.15;

/// 湿声固定的一阶低通（Hz）：再去掉一点齿音。
const WET_TONE: f64 = 9_000.0;

/// 去齿的分频点（Hz）与检波参考幅度。
const DE_HZ: f64 = 3_500.0;
const DE_REF: f64 = 0.05;
const DE_ATTACK_MS: f64 = 1.0;
const DE_RELEASE_MS: f64 = 40.0;

/// 去齿最多压掉的量（线性高频增益从 1 降到 1 - 它）。
const DE_MAX: f64 = 0.85;

/// 混响输入的量：4 个梳状相加之后还要乘它，免得一进来就爆。
const WET_IN: f64 = 0.015;

/// 湿声的补偿增益：梳状相加后偏小，抬一点回去。
const WET_GAIN: f64 = 0.6;

/// 门限增益低到它就当 0：免得一直算次正规数。
const CHOP_FLOOR: f64 = 1.0e-9;

/// 一整套参数（就是 lib.rs 里参数表的值，越界由 [`GatedReverb::process`] 夹回范围）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// 0..100 %
    pub diffusion: f64,
    /// 0..250 ms
    pub predelay_ms: f64,
    /// 0..100 %（100 = 原样，0 = 单声道湿声）
    pub width: f64,
    /// 200..5000 ms（T60）
    pub length_ms: f64,
    /// 0..100 %
    pub mix: f64,
    /// 25..200 %（0.25..2.00 倍房间）
    pub size: f64,
    /// 0..100 %
    pub mod_depth: f64,
    /// 5..200（0.05..2.00 Hz）
    pub mod_speed: f64,
    /// 0..100 %
    pub deesser: f64,
    /// 0..100 %
    pub duck: f64,
    /// 10..500 ms
    pub gate_ms: f64,
    /// 0..100
    pub reverse: f64,
    /// 10..1000 ms：闪避放开的时间常数
    pub duck_rel_ms: f64,
    /// 0..100 %：每次门限打开时湿声先压掉多少
    pub fade_in: f64,
    /// 10..1000 ms：上面这个淡入的时间常数
    pub fade_rel_ms: f64,
    /// 10..1000 ms：门限关掉之后 30 dB 用多久
    pub gate_rel_ms: f64,
    /// 0..100 ms：门限打开时的软化时间（0 = 一步到位）
    pub soft_ms: f64,
    /// 10..1000 ms：反向包络的起音时间
    pub attack_ms: f64,
    /// -1 / 0 / +1：梳状整体降 / 不 / 升一个八度
    pub octave: f64,
    /// 0..24 dB：闪避的满量程
    pub range_db: f64,
    /// 0..2：混响类型（0 = Hall、1 = Plate、2 = Spring）
    pub ty: f64,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            diffusion: 50.0,
            predelay_ms: 20.0,
            width: 100.0,
            length_ms: 2_500.0,
            mix: 50.0,
            size: 100.0,
            mod_depth: 20.0,
            mod_speed: 50.0,
            deesser: 0.0,
            duck: 0.0,
            gate_ms: 120.0,
            reverse: 0.0,
            duck_rel_ms: 300.0,
            fade_in: 0.0,
            fade_rel_ms: 300.0,
            gate_rel_ms: 200.0,
            soft_ms: 0.0,
            attack_ms: 500.0,
            octave: 0.0,
            range_db: 12.0,
            ty: 0.0,
        }
    }
}

/// 把参数夹进范围；NaN / 无穷退回下限（不会把 NaN 带进滤波器）。
fn clean(v: f64, lo: f64, hi: f64) -> f64 {
    if v.is_finite() { v.clamp(lo, hi) } else { lo }
}

/// 一阶指数平滑的系数：时间常数 `ms` 毫秒、采样率 `rate` 时，每个样点把差值吃掉这么多。
fn one_pole(ms: f64, rate: f64) -> f64 {
    let tau = (ms * 0.001 * rate).max(1.0);
    1.0 - (-1.0 / tau).exp()
}

/// 一个梳状滤波器：环形缓冲 + 阻尼低通的状态 + 基准延迟（还没乘 SIZE）。
struct Comb {
    buf: Vec<f64>,
    idx: usize,
    filt: f64,
    /// 触发线以上这一个梳状的延迟（采样点，已按采样率缩放并加上右声道偏移）。
    base: f64,
}

/// 一个全通滤波器：环形缓冲（延迟就是缓冲长度）。
struct AllPass {
    buf: Vec<f64>,
    idx: usize,
}

/// 一条预延迟线：定长环形缓冲，读取位置由 `pd` 决定。
#[derive(Default)]
struct Delay {
    buf: Vec<f64>,
    idx: usize,
}

/// 带预延迟、扩散、调制、去齿、门限、闪避与反向包络的立体声混响。
pub struct GatedReverb {
    /// 当前采样率（`process` 只读）。
    rate: f64,
    /// 8 个梳状：前 4 个是左声道、后 4 个是右声道。
    combs: Vec<Comb>,
    /// 4 个全通：前 2 个是左声道、后 2 个是右声道。
    aps: Vec<AllPass>,
    /// 左右各一条预延迟线。
    pre: [Delay; 2],
    /// 输入包络（线性幅度），门限触发和侧链闪避共用。
    env: f64,
    /// 门限还剩多少样点：大于 0 时门全开。
    hold: f64,
    /// 门限增益：1 = 全开，按指数掉到 0。
    chop: f64,
    /// 湿声低通的左右状态。
    lp: [f64; 2],
    /// 侧链闪避增益：1 = 不压，0 = 压到底。
    duck: f64,
    /// 每次门限打开时的湿声淡入增益：从 `1 - fade_in` 一步一阶地回到 1。
    fade: f64,
    /// 门限上一次触发之后走了多少样点（反向包络的起音用）。
    since: f64,
    /// 去齿：分频低通的左右状态、高频检波的左右状态。
    de_lp: [f64; 2],
    de_env: [f64; 2],
    /// 调制 LFO 的相位（0..1）。
    mod_phase: f64,
}

impl GatedReverb {
    /// 按 `rate` 建好缓冲；`rate` 不像话（0 / 负数 / NaN）时按 48 kHz。
    pub fn new(rate: f64) -> Self {
        let mut s = Self {
            rate: FALLBACK_RATE,
            combs: Vec::with_capacity(8),
            aps: Vec::with_capacity(4),
            pre: [Delay::default(), Delay::default()],
            env: 0.0,
            hold: 0.0,
            chop: 1.0,
            lp: [0.0; 2],
            duck: 1.0,
            fade: 1.0,
            since: 0.0,
            de_lp: [0.0; 2],
            de_env: [0.0; 2],
            mod_phase: 0.0,
        };
        s.set_sample_rate(rate);
        s
    }

    /// 换采样率：按比例重建所有延迟线，然后清空状态。
    ///
    /// 只有这里和 [`GatedReverb::new`] 会分配；音频线程的 `process` 不会。
    pub fn set_sample_rate(&mut self, rate: f64) {
        let rate = if rate.is_finite() && rate > 0.0 { rate.min(MAX_RATE) } else { FALLBACK_RATE };
        self.rate = rate;
        self.combs.clear();
        self.aps.clear();
        let mod_max = MOD_MAX_MS * 0.001 * rate;
        for side in 0..2usize {
            // 右声道的延迟线比左声道长一点，两边不会完全一样。
            let spread = if side == 0 { 0.0 } else { SPREAD };
            for &tuning in COMB_TUNING.iter() {
                let base = tuning as f64 * rate / BASE_RATE + spread;
                let len = ((base * MAX_SIZE * OCT_MAX + mod_max + 4.0).ceil() as usize).max(8);
                self.combs.push(Comb { buf: vec![0.0; len], idx: 0, filt: 0.0, base });
            }
            for &tuning in AP_TUNING.iter() {
                let base = tuning as f64 * rate / BASE_RATE + spread;
                let len = ((base + 4.0).ceil() as usize).max(4);
                self.aps.push(AllPass { buf: vec![0.0; len], idx: 0 });
            }
        }
        let pd_len = (MAX_PREDELAY_MS * 0.001 * rate).ceil() as usize + 4;
        self.pre = [Delay { buf: vec![0.0; pd_len], idx: 0 }, Delay { buf: vec![0.0; pd_len], idx: 0 }];
        self.reset();
    }

    /// 忘掉延迟线、包络、门限计时和 LFO，像一首歌的开头。
    pub fn reset(&mut self) {
        for c in self.combs.iter_mut() {
            c.buf.fill(0.0);
            c.idx = 0;
            c.filt = 0.0;
        }
        for a in self.aps.iter_mut() {
            a.buf.fill(0.0);
            a.idx = 0;
        }
        for d in self.pre.iter_mut() {
            d.buf.fill(0.0);
            d.idx = 0;
        }
        self.env = 0.0;
        self.hold = 0.0;
        self.chop = 1.0;
        self.lp = [0.0; 2];
        self.duck = 1.0;
        self.fade = 1.0;
        self.since = 0.0;
        self.de_lp = [0.0; 2];
        self.de_env = [0.0; 2];
        self.mod_phase = 0.0;
    }

    /// 处理一块。参数原值进来自带夹取，越界、NaN、无穷都不会伤到滤波器。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], p: &Params) {
        let n = left.len().min(right.len());
        // 缓冲没建好（或长度不对）就什么都不做：不碰半个样点。
        if n == 0 || self.combs.len() < 8 || self.aps.len() < 4 || self.pre[0].buf.len() < 8 {
            return;
        }

        let diffusion = clean(p.diffusion, 0.0, 100.0) / 100.0;
        let predelay_ms = clean(p.predelay_ms, 0.0, 250.0);
        let width = clean(p.width, 0.0, 100.0) / 100.0;
        let length_s = clean(p.length_ms, 200.0, 5_000.0) / 1_000.0;
        let mix = clean(p.mix, 0.0, 100.0) / 100.0;
        let size = clean(p.size, 25.0, 200.0) / 100.0;
        let depth = clean(p.mod_depth, 0.0, 100.0) / 100.0;
        let speed = clean(p.mod_speed, 5.0, 200.0) / 100.0;
        let deess = clean(p.deesser, 0.0, 100.0) / 100.0;
        let duck_depth = clean(p.duck, 0.0, 100.0) / 100.0;
        let gate_ms = clean(p.gate_ms, 10.0, 500.0);
        let reverse = clean(p.reverse, 0.0, 100.0) / 100.0;
        let range_db = clean(p.range_db, 0.0, 24.0);
        let fade_depth = clean(p.fade_in, 0.0, 100.0) / 100.0;
        let gate_rel_ms = clean(p.gate_rel_ms, 10.0, 1000.0);
        let soft_ms = clean(p.soft_ms, 0.0, 100.0);
        let attack_ms = clean(p.attack_ms, 10.0, 1000.0);
        // 八度：+1 让梳状共振升一个八度（延迟减半），-1 降一个八度（延迟翻倍）。
        let oct = 2f64.powf(-clean(p.octave, -1.0, 1.0));

        // 全通系数：扩散越大，尾巴越碎。
        let g = 0.20 + 0.65 * diffusion;

        // 混响类型：Hall 用标准 Freeverb 梳状长度，Plate 缩一半（更密），Spring 缩四分之一（更短更金属）。
        // 阻尼也随类型变：Spring 最亮（阻尼最小）。
        let ty = clean(p.ty, 0.0, 2.0).floor() as usize;
        let type_scale = [1.0, 0.5, 0.25][ty];
        let type_damp = [0.15, 0.1, 0.05][ty];

        // 梳状的阻尼低通。
        let damp1 = type_damp;
        let damp2 = 1.0 - damp1;

        // 湿声固定低通。
        let wet_coef = (1.0 - (-std::f64::consts::TAU * WET_TONE / self.rate).exp()).clamp(0.0, 1.0);

        // 去齿：分频低通与高频检波。
        let de_coef = (1.0 - (-std::f64::consts::TAU * DE_HZ / self.rate).exp()).clamp(0.0, 1.0);
        let de_atk = one_pole(DE_ATTACK_MS, self.rate);
        let de_rel = one_pole(DE_RELEASE_MS, self.rate);

        // 包络与侧链的平滑系数。
        let env_atk = one_pole(ENV_ATTACK_MS, self.rate);
        let env_rel = one_pole(ENV_RELEASE_MS, self.rate);
        let duck_atk = one_pole(DUCK_ATTACK_MS, self.rate);
        let duck_rel = one_pole(clean(p.duck_rel_ms, 10.0, 1000.0), self.rate);
        // 湿声淡入（每次门限重新打开）：0 % 时不起作用，所以系数取 1 也只是一步到位。
        let fade_coef = one_pole(clean(p.fade_rel_ms, 10.0, 1000.0), self.rate);
        // 门限打开时的软化：0 ms 就是原来的硬开关（系数 1）。
        let soft_coef = if soft_ms > 0.0 { one_pole(soft_ms, self.rate) } else { 1.0 };

        // 门限：计时器长度；关掉之后的指数，30 dB 用掉 GATE REL。
        let gate_samples = gate_ms * 0.001 * self.rate;
        let tau_ms = gate_rel_ms * DB_PER_TAU / CHOP_DB;
        let chop_coef = (-1.0 / (tau_ms * 0.001 * self.rate).max(1.0)).exp();
        // 反向包络的起音：样点数，至少 1。
        let atk_samples = (attack_ms * 0.001 * self.rate).max(1.0);

        // 预延迟的样点数：夹在缓冲长度之内。
        let pd_len = self.pre[0].buf.len();
        let pd = ((predelay_ms * 0.001 * self.rate).round() as usize).min(pd_len.saturating_sub(1));

        // 调制幅度（采样点）。
        let mod_amp = depth * MOD_MAX_MS * 0.001 * self.rate;

        // 每个梳状的反馈量：T60 = LENGTH，延迟由 SIZE 与 OCTAVE 缩放（夹在缓冲最长的那一档内）。
        let mut fb = [[0.0f64; 4]; 2];
        for side in 0..2usize {
            for k in 0..4usize {
                let c = &self.combs[side * 4 + k];
                let max_delay = (c.buf.len() - 2) as f64;
                let d = (c.base * size * oct * type_scale).min(max_delay) / self.rate;
                fb[side][k] = 10f64.powf(-3.0 * d / length_s).clamp(0.20, 0.965);
            }
        }

        let dry = 1.0 - mix;

        for i in 0..n {
            // 输入里的 NaN / 无穷当静音，别带进滤波器。
            let in_l = if left[i].is_finite() { left[i] as f64 } else { 0.0 };
            let in_r = if right[i].is_finite() { right[i] as f64 } else { 0.0 };

            // 输入包络：左右取大，起音快、回落慢。
            let peak = in_l.abs().max(in_r.abs());
            let env_coef = if peak > self.env { env_atk } else { env_rel };
            self.env += (peak - self.env) * env_coef;

            // 门限计时：过线就重置成整段 gate。刚从关着变成开着的这一下，湿声的淡入从头开始。
            if self.env > TRIGGER {
                if self.hold <= 0.0 {
                    self.fade = 1.0 - fade_depth;
                }
                self.hold = gate_samples;
            }
            self.since += 1.0;
            if self.hold > 0.0 {
                // 开着：SOFT TRANSIENT 决定升到 1 有多软（0 ms 就是一步到 1）。
                if soft_coef < 1.0 {
                    self.chop += (1.0 - self.chop) * soft_coef;
                } else {
                    self.chop = 1.0;
                }
                self.hold = (self.hold - 1.0).max(0.0);
                // 门限开着、输入也还过线：反向包络的起音从这里重新算。
                if self.env > TRIGGER {
                    self.since = 0.0;
                }
            } else {
                self.chop *= chop_coef;
                if self.chop < CHOP_FLOOR {
                    self.chop = 0.0;
                }
            }

            // 湿声淡入：每次门限重新打开时先压掉 fade_in %，再用 FADE REL 一阶淡回 1（淡入量调回 0 也会自己回到 1）。
            self.fade += (1.0 - self.fade) * fade_coef;

            // 侧链闪避：输入越大湿声越小。RANGE 是满量程 dB，DUCK 是它的百分之几，所以压下去的量是二者的积。
            let duck_lin = if range_db > 0.0 { 10f64.powf(-(range_db * duck_depth) / 20.0) } else { 1.0 };
            let target = 1.0 - (1.0 - duck_lin) * (self.env / DUCK_REF).clamp(0.0, 1.0);
            let duck_coef = if target < self.duck { duck_atk } else { duck_rel };
            self.duck += (target - self.duck) * duck_coef;

            // 反向包络：门限这一段里按 ATTACK 的指数从 1 - reverse 升到 1。
            let rise = 1.0 - (-3.0 * self.since / atk_samples).exp();
            let rev_gain = 1.0 - reverse * (1.0 - rise);

            // LFO：左右相差 90°，湿声才不是一条死板的正弦。
            self.mod_phase += speed / self.rate;
            if self.mod_phase >= 1.0 {
                self.mod_phase -= self.mod_phase.floor();
            }
            let lfo = [
                (std::f64::consts::TAU * self.mod_phase).sin(),
                (std::f64::consts::TAU * (self.mod_phase + 0.25)).sin(),
            ];

            // 预延迟：先写当前样点再读，`pd = 0` 时读到的就是当前样点。
            let mut rev_in = [0.0f64; 2];
            for side in 0..2usize {
                let d = &mut self.pre[side];
                let len = d.buf.len();
                d.buf[d.idx] = if side == 0 { in_l } else { in_r };
                let read = (d.idx + len - pd) % len;
                rev_in[side] = d.buf[read];
                d.idx = if d.idx + 1 == len { 0 } else { d.idx + 1 };
            }

            // 去齿：把高频单独检波，过线就压掉一部分，再和低频合回去。
            for side in 0..2usize {
                let x = rev_in[side];
                self.de_lp[side] += (x - self.de_lp[side]) * de_coef;
                let hp = x - self.de_lp[side];
                let a = hp.abs();
                let c = if a > self.de_env[side] { de_atk } else { de_rel };
                self.de_env[side] += (a - self.de_env[side]) * c;
                let over = (self.de_env[side] / DE_REF).clamp(0.0, 1.0);
                let hp_gain = 1.0 - DE_MAX * deess * over;
                rev_in[side] = (self.de_lp[side] + hp * hp_gain) * WET_IN;
            }

            let mut wet = [0.0f64; 2];
            for side in 0..2usize {
                let input = rev_in[side];
                let mod_s = lfo[side] * mod_amp;
                // 先过 4 个并联梳状：输出相加，带阻尼。
                let mut acc = 0.0f64;
                for k in 0..4usize {
                    let c = &mut self.combs[side * 4 + k];
                    let len = c.buf.len();
                    // 读取位置 = 写位置 - 延迟；延迟随 SIZE / OCTAVE 与 LFO 变，缓冲按最大值留好。
                    let mut delay = c.base * size * oct + mod_s;
                    if delay < 2.0 {
                        delay = 2.0;
                    }
                    let max_delay = (len - 2) as f64;
                    if delay > max_delay {
                        delay = max_delay;
                    }
                    let pos = c.idx as f64 - delay;
                    let pos = if pos < 0.0 { pos + len as f64 } else { pos };
                    let base = pos.floor();
                    let i0 = (base as usize).min(len - 1);
                    let frac = pos - base;
                    let i1 = if i0 + 1 == len { 0 } else { i0 + 1 };
                    let out = c.buf[i0] + (c.buf[i1] - c.buf[i0]) * frac;
                    c.filt = out * damp2 + c.filt * damp1;
                    c.buf[c.idx] = input + c.filt * fb[side][k];
                    c.idx = if c.idx + 1 == len { 0 } else { c.idx + 1 };
                    acc += out;
                }
                // 再过 2 个串联全通：把梳状的金属味磨掉，系数由 DIFFUSION 决定。
                for k in 0..2usize {
                    let a = &mut self.aps[side * 2 + k];
                    let len = a.buf.len();
                    let out = a.buf[a.idx];
                    let y = out - g * acc;
                    a.buf[a.idx] = acc + g * y;
                    a.idx = if a.idx + 1 == len { 0 } else { a.idx + 1 };
                    acc = y;
                }
                // 固定低通，然后乘上补偿增益。
                self.lp[side] += (acc - self.lp[side]) * wet_coef;
                wet[side] = self.lp[side] * WET_GAIN;
            }

            // 宽度：M/S 里把 side 按 WIDTH 缩放（0 = 单声道湿声）。
            let mid = (wet[0] + wet[1]) * 0.5;
            let side = (wet[0] - wet[1]) * 0.5 * width;
            wet[0] = mid + side;
            wet[1] = mid - side;

            let gain = self.chop * self.duck * self.fade * rev_gain;

            // 干湿混合：mix = 0 时原样放行。
            let out_l = in_l * dry + wet[0] * gain * mix;
            let out_r = in_r * dry + wet[1] * gain * mix;
            left[i] = out_l as f32;
            right[i] = out_r as f32;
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

    /// 一块一块地处理，模拟宿主的分块调用。
    fn run(d: &mut GatedReverb, l: &mut [f32], r: &mut [f32], p: &Params) {
        for (bl, br) in l.chunks_mut(512).zip(r.chunks_mut(512)) {
            d.process(bl, br, p);
        }
    }

    /// 峰值。
    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0f32, |m, &v| m.max(v.abs()))
    }

    /// 能量。
    fn energy(x: &[f32]) -> f64 {
        x.iter().map(|&v| (v as f64) * (v as f64)).sum()
    }

    #[test]
    fn mix_at_zero_is_a_clean_bypass() {
        let n = 9_600;
        let (mut l, mut r) = sine(440.0, 0.3, n);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut d = GatedReverb::new(RATE);
        let p = Params { mix: 0.0, ..Params::default() };
        run(&mut d, &mut l, &mut r, &p);
        // mix = 0：一点混响都不掺，左右样点和输入完全一样。
        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }

    #[test]
    fn the_gate_chops_the_tail_after_gate_ms() {
        let rate = RATE as usize;
        let burst = rate / 10; // 100 ms 的敲击
        let rest = rate; // 之后 1 秒空白
        let (mut l, mut r) = sine(1_000.0, 0.5, burst + rest);
        // 敲一下就没有了：后面全是空白，只剩混响自己的尾巴。
        l[burst..].fill(0.0);
        r[burst..].fill(0.0);
        let mut d = GatedReverb::new(RATE);
        // GATE REL 收紧到 40 ms：门限切下去要干脆，才看得到「尾巴被切掉」。
        let p = Params { gate_ms: 80.0, length_ms: 2_500.0, mix: 100.0, gate_rel_ms: 40.0, ..Params::default() };
        d.process(&mut l, &mut r, &p);

        // 敲完 20..100 ms：门还开着（门限计时 + 包络回落），尾巴在。
        let open = peak(&l[burst + rate / 50..burst + rate / 10]);
        // 敲完 400..600 ms：门早就关死，尾巴被切没了。
        let late = peak(&l[burst + rate * 2 / 5..burst + rate * 3 / 5]);
        assert!(open > 1.0e-3, "门开着的时候没有尾巴：{open}");
        assert!(late < 1.0e-5, "门限之后还有声音：{late}");
        assert!(late < open * 1.0e-4, "门限之后尾巴没被切掉：{late} vs {open}");
    }

    #[test]
    fn sidechain_ducks_the_wet_signal() {
        let n = 48_000;
        let (l, r) = sine(220.0, 0.5, n);

        // 不加闪避：湿声全量。
        let (mut open_l, mut open_r) = (l.clone(), r.clone());
        let mut d = GatedReverb::new(RATE);
        let p = Params { gate_ms: 200.0, mix: 100.0, ..Params::default() };
        run(&mut d, &mut open_l, &mut open_r, &p);

        // 闪避 80 %：输入一直在，湿声应该被压下去一大截。
        let (mut duck_l, mut duck_r) = (l.clone(), r.clone());
        let mut d = GatedReverb::new(RATE);
        let p = Params { gate_ms: 200.0, duck: 80.0, mix: 100.0, ..Params::default() };
        run(&mut d, &mut duck_l, &mut duck_r, &p);

        // 后半段（闪避早就稳住）比较湿声能量。
        let half = n / 2;
        let open = energy(&open_l[half..]) + energy(&open_r[half..]);
        let ducked = energy(&duck_l[half..]) + energy(&duck_r[half..]);
        assert!(open > 0.0, "没有湿声");
        assert!(ducked < open * 0.5, "闪避没有把湿声压下去：{ducked} vs {open}");
    }

    #[test]
    fn predelay_holds_the_wet_signal_back() {
        let rate = RATE as usize;
        let n = rate / 2;
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        // 一个冲激：后面只有预延迟 + 混响自己的尾巴。
        l[0] = 0.8;
        r[0] = 0.8;
        let mut d = GatedReverb::new(RATE);
        let p = Params { predelay_ms: 100.0, gate_ms: 500.0, length_ms: 3_000.0, mix: 100.0, ..Params::default() };
        d.process(&mut l, &mut r, &p);
        // 前 90 ms 湿声还没出来。
        let early = peak(&l[..rate / 11]);
        // 110..300 ms：预延迟已经过去，湿声在响。
        let later = peak(&l[rate / 9..rate / 3]);
        assert!(early < 1.0e-9, "预延迟之前就有湿声：{early}");
        assert!(later > 1.0e-4, "预延迟之后没有湿声：{later}");
    }

    #[test]
    fn width_at_zero_folds_the_wet_signal_to_mono() {
        let n = 24_000;
        let (mut l, mut r) = sine(330.0, 0.3, n);
        // 左右给成不同的信号，宽度才有东西可缩。
        for (i, v) in r.iter_mut().enumerate() {
            *v *= if i % 2 == 0 { 1.0 } else { -1.0 };
        }
        let mut d = GatedReverb::new(RATE);
        let p = Params { width: 0.0, mix: 100.0, gate_ms: 500.0, ..Params::default() };
        run(&mut d, &mut l, &mut r, &p);
        // 宽度 0：湿声只剩 mid，左右完全一样。
        for i in 0..n {
            assert_eq!(l[i], r[i], "第 {i} 个样点左右不一样");
        }
    }

    #[test]
    fn reverse_makes_the_wet_swell_instead_of_starting_full() {
        let rate = RATE as usize;
        let n = rate / 2;
        let (l, r) = sine(440.0, 0.4, n);

        let (mut flat_l, mut flat_r) = (l.clone(), r.clone());
        let mut d = GatedReverb::new(RATE);
        let p = Params { gate_ms: 300.0, length_ms: 3_000.0, mix: 100.0, ..Params::default() };
        run(&mut d, &mut flat_l, &mut flat_r, &p);

        let (mut rev_l, mut rev_r) = (l.clone(), r.clone());
        let mut d = GatedReverb::new(RATE);
        let p = Params { gate_ms: 300.0, length_ms: 3_000.0, mix: 100.0, reverse: 100.0, ..Params::default() };
        run(&mut d, &mut rev_l, &mut rev_r, &p);

        // 输入还在响的这半段，反向拉满时湿声被压住，等门限那一段才涨起来。
        let flat = energy(&flat_l) + energy(&flat_r);
        let rev = energy(&rev_l) + energy(&rev_r);
        assert!(flat > 0.0, "没有湿声");
        assert!(rev < flat * 0.2, "反向没有压住开头：{rev} vs {flat}");
    }

    #[test]
    fn gate_rel_holds_the_chop_open_longer() {
        let n = RATE as usize;
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        for i in 0..n / 10 {
            let x = (0.5 * (std::f64::consts::TAU * 1_000.0 * i as f64 / RATE).sin()) as f32;
            l[i] = x;
            r[i] = x;
        }
        let (mut fast_l, mut fast_r) = (l.clone(), r.clone());
        let (mut slow_l, mut slow_r) = (l, r);
        let mut d = GatedReverb::new(RATE);
        let p = Params { gate_ms: 80.0, mix: 100.0, gate_rel_ms: 20.0, ..Params::default() };
        d.process(&mut fast_l, &mut fast_r, &p);
        let mut d = GatedReverb::new(RATE);
        let p = Params { gate_ms: 80.0, mix: 100.0, gate_rel_ms: 600.0, ..Params::default() };
        d.process(&mut slow_l, &mut slow_r, &p);
        // 敲完之后 300..600 ms：REL 短的那个门限早关死了，REL 长的还有尾巴。
        let a = energy(&fast_l[n * 3 / 10..n * 3 / 5]) + energy(&fast_r[n * 3 / 10..n * 3 / 5]);
        let b = energy(&slow_l[n * 3 / 10..n * 3 / 5]) + energy(&slow_r[n * 3 / 10..n * 3 / 5]);
        assert!(b > 1.0e-9, "GATE REL 长的时候也没有尾巴：{b}");
        assert!(b > a * 8.0, "GATE REL 没有把门限留得更久：{b} vs {a}");
    }

    #[test]
    fn octave_retunes_the_combs() {
        let n = RATE as usize / 2;
        let (l, r) = sine(440.0, 0.4, n);
        let (mut plain_l, mut plain_r) = (l.clone(), r.clone());
        let (mut up_l, mut up_r) = (l.clone(), r.clone());
        let (mut down_l, mut down_r) = (l, r);
        let p = Params { gate_ms: 500.0, mix: 100.0, ..Params::default() };
        let mut d = GatedReverb::new(RATE);
        d.process(&mut plain_l, &mut plain_r, &p);
        let p = Params { gate_ms: 500.0, mix: 100.0, octave: 1.0, ..Params::default() };
        let mut d = GatedReverb::new(RATE);
        d.process(&mut up_l, &mut up_r, &p);
        let p = Params { gate_ms: 500.0, mix: 100.0, octave: -1.0, ..Params::default() };
        let mut d = GatedReverb::new(RATE);
        d.process(&mut down_l, &mut down_r, &p);
        // 八度就是换梳状的延迟：同一个冲激出来的尾巴不该和原来逐样点相同。
        assert!(up_l.iter().zip(plain_l.iter()).any(|(a, b)| a != b), "OCTAVE +1 没有换音");
        assert!(down_l.iter().zip(plain_l.iter()).any(|(a, b)| a != b), "OCTAVE -1 没有换音");
        assert!(up_l.iter().chain(down_l.iter()).all(|v| v.is_finite()), "八度出现了 NaN / 无穷");
    }

    #[test]
    fn silly_rates_and_params_do_not_break_it() {
        // 采样率 0：退回 48 kHz，缓冲照样建好。
        let mut d = GatedReverb::new(0.0);
        assert_eq!(d.rate, FALLBACK_RATE);
        assert_eq!(d.combs.len(), 8);
        assert_eq!(d.aps.len(), 4);

        // 全拉满、加 NaN / 无穷：输出仍然是有限值。
        let mut l = vec![0.25f32; 1_024];
        let mut r = vec![-0.25f32; 1_024];
        let p = Params {
            diffusion: f64::NAN,
            predelay_ms: 1.0e9,
            width: f64::INFINITY,
            length_ms: -5.0,
            mix: f64::NAN,
            size: 1.0e9,
            mod_depth: f64::INFINITY,
            mod_speed: f64::NAN,
            deesser: 1.0e9,
            duck: -1.0,
            gate_ms: 0.0,
            reverse: f64::INFINITY,
            duck_rel_ms: f64::NAN,
            fade_in: 1.0e9,
            fade_rel_ms: -5.0,
            gate_rel_ms: 0.0,
            soft_ms: f64::NAN,
            attack_ms: f64::INFINITY,
            octave: 9.0,
            range_db: f64::NAN,
            ty: f64::NAN,
        };
        d.process(&mut l, &mut r, &p);
        assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()), "出现了 NaN / 无穷");
    }
}
