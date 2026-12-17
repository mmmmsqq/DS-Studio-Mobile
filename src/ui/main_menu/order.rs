//! The SONGS page's name order (DS Studio Mobile): a Chinese name sorts by its pinyin (A-Z), a letter name
//! by its Latin letter (case-insensitive, upper case first on a tie), a symbol name by its bytes and without
//! the number rule; letters and Chinese carry the trailing-number rule, the smaller number first and one
//! without a trailing number before them all (`Bag`, `Bag1`, `Bag2`, not `Bag2` before `Bag1`).
//!
//! The three groups' order is `Symbols, Letters, Chinese` unless SETTINGS' `SongNamePriority` lifts one of
//! the last two to the top: letters first is `Letters, Symbols, Chinese`, Chinese first is
//! `Chinese, Symbols, Letters`.
//!
//! A Chinese name's key is the pinyin of its characters, read from [`GB_PINYIN`]: the GB 2312 hanzi in pinyin
//! order (按拼音排序, 6763 字), so a name's first character orders by the first letter of its pinyin
//! (A-Z) and a shared first letter refines by the whole pinyin.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::OnceLock;

use super::library::SongEntry;

/// `SongNamePriority` value: letters first (and Chinese last).
pub const LETTERS_FIRST: u8 = 1;
/// `SongNamePriority` value: Chinese first (and letters last).
pub const CHINESE_FIRST: u8 = 2;

/// What a name's first character is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Symbol,
    Letter,
    Chinese,
}

impl Group {
    fn of(name: &str) -> Self {
        match name.chars().next() {
            Some(c) if is_hanzi(c) => Group::Chinese,
            Some(c) if c.is_alphabetic() => Group::Letter,
            _ => Group::Symbol,
        }
    }

    /// Its place in the order for `priority`: 0 first, brackets from 0 to 2.
    fn rank(self, priority: u8) -> u8 {
        match priority {
            LETTERS_FIRST => match self {
                Group::Letter => 0,
                Group::Symbol => 1,
                Group::Chinese => 2,
            },
            CHINESE_FIRST => match self {
                Group::Chinese => 0,
                Group::Symbol => 1,
                Group::Letter => 2,
            },
            _ => match self {
                Group::Symbol => 0,
                Group::Letter => 1,
                Group::Chinese => 2,
            },
        }
    }
}

/// Whether `c` is a Chinese character (Hanzi): the CJK Unified Ideographs blocks, including the extensions
/// their planes keep.
fn is_hanzi(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F
    )
}

/// The name without its extension (`Bags1.flm` → `Bags1`), for the trailing-number rule. A name with no
/// `.` or one at its start keeps all of it.
fn stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

/// Splits the name into its base and the trailing digits (`Bags12` → `Bags`, 12): `None` without one. A
/// number too big for `u64` saturates (the sort only needs its order among the others).
fn split_number(stem: &str) -> (&str, Option<u64>) {
    let bytes = stem.as_bytes();
    let mut i = bytes.len();
    while i > 0 && bytes[i - 1].is_ascii_digit() {
        i -= 1;
    }
    if i == bytes.len() {
        (stem, None)
    } else {
        (&stem[..i], stem[i..].parse().ok().or(Some(u64::MAX)))
    }
}

/// A name's place in the order within its group: compared only with another name of the same group.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Within {
    /// A symbol name: its name lower-cased, without the number rule.
    Symbol(String),
    /// A letter name: its base lower-cased, whether its first character is lower case (0 upper, 1 lower, 2
    /// neither), its base, and its trailing number (none first).
    Letter(String, u8, String, Option<u64>),
    /// A Chinese name: its characters' pinyin weights, its base, and its trailing number (none first).
    Chinese(Vec<u32>, String, Option<u64>),
}

/// The first character's case weight of a letter name: 0 for an upper-case letter, 1 for a lower-case one
/// (an upper-case letter sorts before the same lower-case one).
fn case_weight(c: Option<char>) -> u8 {
    match c {
        Some(c) if c.is_uppercase() => 0,
        Some(c) if c.is_lowercase() => 1,
        _ => 2,
    }
}

/// One character's weight in a Chinese name's pinyin key: its place in [`GB_PINYIN`]; a character outside
/// it keeps a place after the hanzi by its code point (so the order stays total).
fn weight(c: char) -> u32 {
    if let Some(&rank) = table().get(&c) {
        u32::from(rank)
    } else if is_hanzi(c) {
        0x1_0000 + c as u32
    } else if c.is_ascii_alphabetic() {
        0x2_0000 + u32::from(c.to_ascii_lowercase())
    } else {
        0x3_0000 + c as u32
    }
}

/// The pinyin table, made once: its character in [`GB_PINYIN`].
fn table() -> &'static HashMap<char, u16> {
    static TABLE: OnceLock<HashMap<char, u16>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (GB_PINYIN.chars().enumerate())
            .map(|(i, c)| (c, u16::try_from(i).unwrap_or(u16::MAX)))
            .collect()
    })
}

/// `entry`'s key in the order for `priority`, or `None` for a folder (folders keep their own order).
fn key(entry: &SongEntry, priority: u8) -> Option<(u8, Within)> {
    if entry.is_folder {
        return None;
    }
    let base = stem(&entry.name);
    let group = Group::of(base);
    let within = match group {
        Group::Symbol => Within::Symbol(entry.name.to_lowercase()),
        Group::Letter => {
            let (base, number) = split_number(base);
            Within::Letter(
                base.to_lowercase(),
                case_weight(base.chars().next()),
                base.to_owned(),
                number,
            )
        }
        Group::Chinese => {
            let (base, number) = split_number(base);
            (Within::Chinese(
                base.chars().map(weight).collect(),
                base.to_owned(),
                number,
            ))
        }
    };
    Some((group.rank(priority), within))
}

/// `a` before `b` in the name order for `priority`. Folders (no key) compare by name, without case then
/// byte by byte, as the list always did.
pub fn compare(a: &SongEntry, b: &SongEntry, priority: u8) -> Ordering {
    match (key(a, priority), key(b, priority)) {
        (Some(ka), Some(kb)) => ka.cmp(&kb).then_with(|| a.name.cmp(&b.name)),
        _ => by_name(a, b),
    }
}

/// Names without case first, then byte by byte, so that the order is total.
pub(super) fn by_name(a: &SongEntry, b: &SongEntry) -> Ordering {
    a.name
        .to_lowercase()
        .cmp(&b.name.to_lowercase())
        .then_with(|| a.name.cmp(&b.name))
}

/// The GB 2312 hanzi in pinyin order (`pypinyin`, tone-less): each character's place is its pinyin's
/// alphabetical place, so a name's first character orders by its pinyin's first letter and a shared letter
/// refines by the whole pinyin. Every GB 2312 hanzi is here (6763); a rarer one falls back to its code
/// point after them.
const GB_PINYIN: &str = concat!(
    "啊嗄锕阿哀哎唉嗌嗳埃嫒挨捱暧爱瑷癌皑矮砹碍艾蔼锿隘霭俺埯安岸庵按揞暗案桉氨犴胺谙铵鞍鹌黯昂盎肮傲凹嗷坳奥媪岙廒懊拗敖澳熬獒翱聱螯袄遨鏊鏖骜鳌八叭吧坝岜巴扒把拔捌灞爸疤笆粑罢耙芭茇菝跋钯霸靶魃鲅佰拜捭掰摆擘柏白百稗败伴办半坂扮扳拌搬斑板版班瓣",
    "瘢癍绊舨般钣阪颁傍帮梆棒榜浜磅绑膀蒡蚌谤邦镑保勹包堡孢宝报抱暴煲爆胞苞葆薄褒褓豹趵雹饱鲍鸨龅倍北卑呗备孛悖悲惫杯焙狈碑碚背蓓被褙贝辈邶鐾钡陂鞴鹎坌奔本畚笨苯贲锛嘣崩泵甏甭绷蹦迸俾匕吡哔壁妣婢嬖币庇庳弊弼彼必愎敝比毕毖毙滗濞狴璧畀痹碧秕笔筚箅",
    "篦臂舭荜荸萆蓖蔽薜裨襞跸逼避鄙铋闭陛髀鼻便匾卞变弁忭扁汴煸砭碥窆笾缏编苄蝙褊贬辨辩辫边遍鞭鳊婊彪杓标灬瘭膘表裱镖镳飑飙飚骠髟鳔别憋瘪蹩鳖傧宾彬摈斌槟殡滨濒玢缤膑豳镔髌鬓丙兵冫冰并摒柄炳病禀秉邴饼亳伯剥勃博卜啵帛拨搏播檗波渤玻礴箔簸脖膊舶菠跛",
    "踣钵钹铂饽驳鹁不卟哺埠布怖捕晡步瓿簿补逋部醭钚钸嚓擦礤彩才材猜睬菜蔡裁财踩采参孱惨惭掺残灿璨粲蚕餐骖黪仓伧沧舱苍藏嘈操曹槽漕糙艚艹草螬侧册厕恻测策岑涔噌层曾蹭叉姹察岔差插搽杈查槎檫汊猹碴茬茶衩诧锸镲馇侪拆柴瘥虿豺钗产冁婵廛忏搀潺澶禅缠羼蒇蝉",
    "蟾觇谄谗躔铲镡阐颤馋骣伥倡偿厂唱场娼嫦尝常徜怅惝敞昌昶氅猖畅肠苌菖阊鬯鲳吵嘲巢怊抄晁朝潮炒焯耖超钞坼屮彻扯掣撤澈砗车嗔宸尘忱抻晨榇沉琛碜臣衬谌谶趁辰郴陈龀丞乘呈城埕塍惩成承撑晟枨柽橙澄瞠秤称程蛏裎诚逞酲铖骋侈傺叱吃哧啻嗤坻墀媸尺弛彳持敕斥池",
    "炽痴瘛眵笞篪翅耻茌蚩螭褫赤踟迟饬驰魑鸱齿充冲宠崇忡憧舂艟茺虫铳丑仇俦帱惆愁抽畴瘳瞅稠筹绸臭踌酬雠亍储出刍初厨处怵憷搐杵楚楮樗橱滁畜矗础绌蜍褚触蹰躇锄除雏黜啜嘬揣搋膪踹串传喘巛川椽氚穿舛舡船遄钏创幢床怆疮窗闯吹垂捶棰椎槌炊锤陲唇春椿淳纯莼蝽蠢",
    "醇鹑戳绰踔辍辶龊伺刺呲慈次此瓷疵磁祠糍茈茨词赐辞雌鹚丛从匆囱枞淙琮璁聪苁葱骢凑腠辏促徂殂猝簇粗蔟蹙蹴酢醋撺汆爨窜篡蹿镩催啐崔悴摧榱毳淬璀瘁粹翠脆萃存寸忖村皴厝嵯挫措搓撮痤矬磋脞蹉锉错鹾哒嗒大妲怛打搭沓瘩笪答耷褡达靼鞑代傣呆呔埭岱带待怠戴歹殆",
    "玳甙绐袋贷迨逮骀黛丹但儋单啖弹惮担掸旦殚氮淡澹疸瘅眈箪耽聃胆萏蛋诞赕郸党凼宕当挡档砀荡菪裆谠铛倒刀刂到叨导岛忉悼捣氘焘盗祷稻纛蹈道得德的锝凳噔嶝戥灯登瞪磴等簦蹬邓镫低嘀地堤娣嫡帝底弟抵敌柢棣氐涤滴狄睇砥碲笛第籴缔羝翟荻蒂觌诋谛迪递邸镝骶佃典",
    "坫垫奠巅店惦掂殿淀滇点玷电甸癜癫碘簟踮钿阽靛颠凋刁叼吊掉碉调貂钓铞铫雕鲷叠喋嗲垤堞揲爹牒瓞碟耋蝶谍跌蹀迭鲽丁仃叮啶定玎疔盯碇耵腚订酊钉铤锭顶鼎丢铥东侗冬冻动咚垌岽峒恫懂栋氡洞硐胨胴董鸫兜抖斗痘窦篼蔸蚪豆逗都陡嘟堵妒度杜椟毒渎渡牍犊独督睹碡笃",
    "肚芏蠹读赌镀髑黩断椴段煅短端簖缎锻兑堆对怼憝碓镦队吨囤墩敦沌炖盹盾砘礅趸蹲遁钝顿剁咄哆哚垛堕多夺惰掇朵柁缍舵裰跺踱躲铎俄厄呃噩垩娥婀屙峨恶愕扼腭苊莪萼蛾讹谔轭遏鄂锇锷阏颚额饿鳄鹅鹗诶恩摁蒽二佴儿尔洱珥而耳贰迩铒饵鲕鸸乏伐发垡法珐砝筏罚阀凡反",
    "帆幡梵樊泛烦燔犯畈番矾繁翻范蕃藩蘩贩蹯返钒饭仿匚坊妨房放方枋纺肪舫芳访邡钫防鲂匪吠啡妃废悱扉斐榧沸淝狒痱篚绯翡肥肺腓芾菲蜚诽费镄霏非飞鲱份偾分吩坟奋忿愤棼氛汾瀵焚粉粪纷芬酚鲼鼢丰俸冯凤唪奉封峰枫沣烽疯砜缝葑蜂讽逢酆锋风否缶付伏佛俘俯傅凫副匐",
    "呋咐复夫妇孚孵富幅幞府弗怫扶抚拂拊敷斧服桴氟浮涪滏父甫砩祓福稃符绂绋缚罘肤腐腑腹艴芙苻茯莩菔蚨蜉蝠蝮袱覆讣负赋赙赴趺跗辅辐郛釜阜阝附馥驸鲋鳆麸黻黼伽呷嘎噶尕尜尬旮钆丐垓戤改概溉盖该赅钙陔坩尴干感擀敢旰杆柑橄泔淦澉甘疳矸秆竿绀肝苷赣赶酐冈刚岗",
    "戆杠港筻纲缸罡肛钢告搞杲槁槔皋睾稿篙糕缟羔膏藁诰郜锆镐高个仡割各咯哥哿嗝圪塥戈搁搿格歌疙硌纥胳膈舸葛虼袼铬镉阁隔革骼鬲鸽给亘哏根艮茛跟哽埂庚更梗绠羹耕耿赓鲠供公共功宫工巩廾弓恭拱攻汞珙肱蚣觥贡躬龚佝勾垢够媾岣彀构枸沟狗笱篝缑苟觏诟购遘钩鞲估",
    "古呱咕嘏固姑孤崮故梏毂汩沽牯牿痼瞽箍罟股臌菇菰蛄蛊觚诂谷轱辜酤钴锢雇顾骨鲴鸪鹄鹘鼓刮剐卦寡挂栝瓜聒胍褂诖鸹乖怪拐掴倌关冠官惯掼棺涫灌盥管罐莞观贯馆鳏鹳光咣广桄犷胱逛傀刽刿匦圭妫宄庋归晷柜桂桧炔瑰癸皈硅簋规诡贵跪轨闺鬼鲑鳜龟丨棍滚磙绲衮辊鲧呙",
    "国埚崞帼果椁猓虢蜾蝈裹过郭锅馘哈蛤铪亥嗨孩害氦海胲还醢骇骸函含喊寒悍憨憾捍撖撼旱晗汉汗涵瀚焊焓罕翰菡蚶邗邯酣阚韩顸颔鼾夯杭沆珩绗航颃号嗥嚆嚎壕好昊毫浩濠灏皓耗蒿薅蚝豪貉郝颢何劾合呵和喝嗬壑曷核河涸盍盒禾翮荷菏蚵褐诃贺赫阂阖颌鹤嘿黑很恨狠痕亨",
    "哼恒桁横蘅衡哄宏弘泓洪烘红荭蕻薨虹訇讧轰闳鸿黉侯候厚后吼喉堠後猴瘊篌糇逅骺鲎乎互冱呼唬唿囫壶岵弧忽怙惚户戽扈护斛槲沪浒湖滹烀煳狐猢琥瑚瓠祜笏糊胡葫虍虎蝴觳轷醐鹕鹱划化华哗桦滑猾画花话铧骅坏徊怀槐淮踝唤圜奂宦寰幻患换擐桓欢洹浣涣漶焕獾环痪缓缳",
    "萑豢逭郇锾鬟鲩凰幌徨恍惶慌晃湟潢煌璜癀皇磺篁簧肓荒蝗蟥谎遑隍鳇黄会卉咴哕喙回彗徽恚恢悔惠慧挥晖晦毁汇洄浍灰烩珲秽绘缋茴荟蕙虺蛔蟪讳诙诲贿辉隳麾婚昏浑混溷荤诨阍馄魂伙劐嚯夥惑或攉活火砉祸耠获藿蠖豁货钬锪镬霍丌乩亟伎佶偈冀几击剂剞即及叽吉咭哜唧",
    "圾基墼妓姬嫉季寂寄屐岌嵇嵴己彐忌急悸戟戢技挤掎既暨机极棘楫殛汲洎济激犄玑畸畿疾瘠矶祭积稷稽笄笈箕籍级纪继绩缉羁肌脊芨芰荠蒺蓟蕺藉虮觊计讥记诘赍跻跽辑迹际集霁饥骥髻鲚鲫鸡麂齑价佳假加嘉夹嫁家岬恝戛架枷浃珈甲痂瘕稼笳胛茄荚葭蛱袈袷贾跏迦郏钾铗镓",
    "颊驾件俭健僭兼减剑剪囝坚奸尖建戋戬拣捡搛枧柬检楗歼毽涧渐湔溅煎牮犍监睑硷碱笕笺简箭缄缣翦肩腱舰艰茧荐菅蒹裥见謇谏谫贱趼践踺蹇鉴锏键间鞯饯鲣鹣僵匠奖姜将桨江洚浆犟疆礓糨绛缰耩茳蒋讲豇酱降交佼侥僬剿叫噍姣娇峤徼挢搅教敫椒浇湫焦狡皎矫礁窖绞缴胶脚",
    "艽茭蕉蛟角跤轿较郊酵醮铰饺骄鲛鹪介借劫卩喈嗟姐婕孑届戒截拮捷接揭杰桀洁界疖疥皆睫碣秸竭结羯节芥蚧街解讦诫阶颉骱鲒仅今劲卺噤堇妗尽巾廑斤晋槿津浸烬瑾矜禁筋紧缙荩衿襟觐谨赆近进金钅锦靳馑井京儆兢净刭境婧弪径惊憬敬旌景晶泾獍痉睛竞竟粳精经肼胫腈茎",
    "荆菁警迳镜阱靓靖静颈鲸冂扃炅炯窘迥久九僦厩咎啾就揪救旧柩桕灸玖疚究纠臼舅赳酒阄韭鬏鸠鹫举俱倨具剧句咀局居屦巨惧拒拘据掬桔椐榉榘橘沮炬犋狙琚疽矩窭聚苣苴莒菊菹裾讵趄距踞踽遽醵钜锔锯雎鞠鞫飓驹龃倦卷娟捐桊涓狷眷绢蠲鄄锩镌隽鹃倔决劂厥噘噱嚼孓崛抉",
    "掘撅攫桷橛爝爵獗珏矍绝蕨觉觖诀谲蹶镢俊军君均峻捃浚皲竣菌郡钧骏麇佧卡咔咖喀胩凯剀垲开忾恺慨揩楷蒈铠锎锴侃刊勘坎堪戡槛看瞰砍莰龛亢伉康慷扛抗炕糠钪闶尻拷栲烤犒考铐靠克刻可咳嗑坷壳客岢恪柯棵氪渴溘珂疴瞌磕科稞窠缂苛蝌课轲钶锞颏颗骒髁啃垦恳肯裉龈",
    "吭坑铿倥孔崆恐控空箜口叩寇扣抠眍筘芤蔻刳哭喾堀库枯窟绔苦裤酷骷侉垮夸挎胯跨侩哙块快狯筷脍蒯郐宽款髋况匡哐圹夼旷框狂眶矿筐纩诓诳贶邝亏匮喟喹夔奎岿悝愦愧揆暌溃盔睽窥篑聩葵蒉蝰跬逵隗馈馗魁困坤悃捆昆琨醌锟阃髡鲲廓扩括蛞阔剌啦喇垃拉旯瘌砬腊蜡辣邋",
    "崃徕来涞濑癞睐籁莱赉赖铼兰婪岚懒拦揽斓栏榄滥漤澜烂篮缆罱蓝褴览谰镧阑啷廊朗榔浪狼琅稂莨蒗螂郎锒阆佬劳唠姥崂捞栳涝潦烙牢痨老耢酪醪铑铹乐了仂叻泐肋鳓儡勒嘞垒嫘擂檑泪磊类累缧羸耒蕾诔酹镭雷冷塄愣棱楞丽例俐俚俪傈利力励历厉厘吏呖哩唳喱坜娌嫠戾李枥",
    "栎栗梨沥溧漓澧犁狸猁理璃疠疬痢砺砾礼离立笠篥篱粒粝缡罹苈荔莅莉蓠藜蛎蜊蠡詈跞轹逦郦醴里锂隶雳骊鲡鲤鳢鹂黎黧俩奁帘廉怜恋敛楝殓涟潋濂炼琏练联脸臁莲蔹蠊裢裣连链镰鲢两亮凉墚晾梁椋粮粱良谅踉辆量魉僚嘹寥寮尥廖撂撩料燎獠疗缭聊蓼辽钌镣鹩冽列劣咧埒捩",
    "洌烈猎裂趔躐鬣临凛吝啉嶙廪懔拎林檩淋琳瞵磷粼膦蔺赁躏辚遴邻霖鳞麟令伶凌另呤囹岭柃棂泠灵玲瓴绫羚翎聆苓菱蛉酃铃陵零领鲮龄六刘旒柳榴流浏溜熘琉留瘤硫绺遛鎏锍镏馏骝鹨咙垄垅拢栊泷珑癃砻窿笼聋胧茏陇隆龙偻喽娄嵝搂楼漏瘘篓耧蒌蝼镂陋髅卢卤噜垆庐录戮掳",
    "撸栌橹氇泸渌漉潞炉璐碌禄簏胪舻芦虏赂路轳辂辘逯镥陆露颅鲁鲈鸬鹭鹿麓乱卵娈孪峦挛栾滦脔銮鸾仑伦囵抡沦纶论轮倮摞椤泺洛漯猡珞瘰箩络罗脶荦萝落螺蠃裸逻锣镙雒骆骡侣吕屡履律捋旅榈氯滤率稆绿缕膂虑褛铝闾驴掠略锊吗唛嘛妈嬷杩犸玛码蚂蟆马骂麻买劢卖埋脉荬",
    "迈霾麦墁幔慢曼满漫熳瞒缦蔓蛮螨谩镘鞔颟馒鳗忙氓漭盲硭芒茫莽蟒邙冒卯峁帽懋旄昴毛泖牦猫瑁瞀矛耄茂茅茆蝥蟊袤貌贸铆锚髦么妹媒媚寐嵋昧枚梅楣每没浼湄煤猸玫眉美莓袂酶镁镅霉魅鹛们懑扪焖钔门闷勐孟懵朦梦檬猛甍盟瞢礞艋艨萌蒙虻蜢蠓锰冖咪嘧宓密幂弥弭敉汨",
    "泌猕眯祢秘米糜糸縻脒芈蘼蜜觅谜谧迷醚靡麋免冕勉娩宀棉沔渑湎眄眠绵缅腼面喵妙庙描杪淼渺眇瞄秒缈苗藐邈鹋乜咩灭篾蔑蠛岷悯愍抿敏民泯珉皿缗苠闵闽鳘黾冥名命明暝溟瞑茗螟酩铭鸣谬墨嫫寞抹摩摸摹末模殁沫漠瘼磨秣耱膜茉莫蓦蘑谟貊貘镆陌馍魔麽默侔哞某牟眸缪",
    "蛑谋鍪亩仫募坶墓姆幕慕拇暮木母毪沐牡牧目睦穆苜钼嗯呐哪娜拿捺纳肭衲那钠镎乃奈奶柰氖耐艿萘鼐南喃囡楠男腩蝻赧难囊囔攮曩馕呶垴孬恼挠淖猱瑙硇脑蛲铙闹呢疒讷内馁嫩恁能伲你倪匿坭妮尼怩拟旎昵泥溺猊睨腻逆铌霓鲵埝年廿念拈捻撵碾蔫辇辗鲇鲶黏娘酿嬲尿脲茑",
    "袅鸟啮嗫孽捏涅聂臬蘖蹑镊镍陧颞您佞凝咛宁拧柠泞狞甯聍妞忸扭牛狃纽钮侬农哝弄浓脓耨努奴孥弩怒胬驽暖傩喏懦挪搦糯诺锘女恧衄钕疟虐哦喔噢偶呕怄欧殴沤瓯耦藕讴鸥啪帕怕杷爬琶筢葩趴俳哌徘拍排派湃牌蒎判叛拚攀泮潘爿畔盘盼磐蟠袢襻蹒乓庞彷旁滂耪胖螃逄刨匏",
    "咆庖抛泡炮狍疱脬袍跑佩呸培帔旆沛胚裴赔辔配醅锫陪霈喷湓盆嘭堋彭怦抨捧朋棚澎烹砰硼碰篷膨蓬蟛鹏丕仳僻劈匹啤噼圮坯埤媲屁庀批披擗枇毗淠琵甓疋疲痞癖皮睥砒纰罴脾芘蚍蜱譬貔辟邳郫铍陴霹鼙偏片犏篇翩胼谝蹁骈骗剽嘌嫖殍漂瓢瞟票缥螵飘丿撇氕瞥苤品姘嫔拼榀",
    "牝聘贫频颦乒俜凭坪娉屏平枰瓶苹萍评鲆叵坡婆泊泼珀皤破笸粕迫鄱钋钷颇魄剖掊裒仆匍噗圃埔扑攴攵普曝朴氆浦溥濮瀑璞脯莆菩葡蒲谱蹼铺镤镨七乞亓企俟其凄启嘁器圻奇契妻屺岂岐崎弃憩戚旗期杞柒栖桤棋槭欺歧气汔汽沏泣淇漆琦琪畦砌碛祁祈祺綦綮绮耆脐芑芪萁萋葺",
    "蕲蛴蜞讫起蹊迄颀骐骑鳍麒齐恰掐洽葜髂乾仟佥倩凵前千堑岍嵌悭愆慊扦掮搴椠欠歉浅潜牵签箝缱肷芊芡茜虔褰谦谴迁遣钎钤钱钳铅阡骞黔丬呛墙嫱强戕戗抢枪樯炝羌羟腔蔷蜣襁跄锖锵镪乔侨俏劁峭巧悄愀憔撬敲桥樵橇瞧硗窍缲翘荞诮谯跷锹鞒鞘且切妾怯惬挈窃箧郄锲亲侵",
    "勤吣嗪噙寝揿擒檎沁溱琴禽秦芩芹螓衾钦锓倾卿圊庆情擎晴檠氢氰清磬箐罄苘蜻謦请轻青顷鲭黥琼穷穹筇芎茕蛩跫邛銎丘俅囚巯楸求泅犰球秋糗虬蚯蝤裘赇逑遒邱酋鳅鼽劬区去取娶屈岖曲朐氍渠璩癯瞿磲祛蕖蘧蛆蛐蠼衢觑诎趋趣躯阒驱鸲麴黢龋全券劝圈悛拳权泉犬犭畎痊筌",
    "绻荃蜷诠辁醛铨颧鬈却悫榷瘸确缺阕阙雀鹊群裙逡冉染然燃苒蚺髯嚷壤攘瓤禳穰让娆扰桡绕荛饶惹热人亻仁仞任刃壬妊忍稔纫荏葚衽认轫韧饪仍扔日冗容嵘戎榕溶熔狨绒肜茸荣蓉蝾融揉柔糅肉蹂鞣乳儒入嚅如孺汝洳溽濡缛茹蓐薷蠕褥襦辱铷颥朊软阮枘瑞睿芮蕊蕤蚋锐润闰偌",
    "弱箬若仨卅挲撒洒脎萨飒噻塞腮赛鳃三伞叁散毵糁馓丧嗓搡桑磉颡埽嫂扫搔瘙缫臊骚鳋啬涩瑟穑色铯森僧傻刹厦唼啥杀歃沙煞痧砂纱莎裟铩霎鲨晒筛酾删剡善埏姗嬗山彡扇擅杉汕潸煽珊疝缮膳膻舢芟苫蟮衫讪赡跚鄯钐闪陕骟鳝上伤商垧墒尚晌殇熵绱裳觞赏劭勺哨少捎梢潲烧",
    "稍筲绍艄芍苕蛸邵韶佘厍奢射慑摄歙涉滠猞畲社舌舍蛇设赊赦麝什伸呻哂娠婶审慎椹沈深渖渗甚申矧砷神绅肾胂莘蜃诜谂身剩升圣声嵊牲生甥盛省眚笙绳胜世事仕似使侍势匙十史嗜噬埘士失始实室尸屎市师式弑恃拭拾施时是柿氏湿炻狮矢石示礻筮舐莳蓍虱蚀螫视誓识试诗谥",
    "豉豕贳轼适逝释铈食饣饰驶鲥鲺兽受售守寿手扌授收狩瘦绶艏首书倏叔塾墅姝孰属庶恕戍抒摅数暑曙术束枢树梳殊殳毹沭淑漱澍熟疏秫竖纾署腧舒菽蔬薯蜀赎输述黍鼠刷唰耍帅摔甩蟀衰拴栓涮闩双孀爽霜水氵睡税谁吮瞬舜顺妁搠朔槊烁硕蒴说铄丝兕厮厶司咝嗣嘶四姒寺巳思",
    "撕斯死汜泗澌祀私笥纟缌耜肆蛳锶饲驷鸶凇宋崧嵩忪怂悚松淞竦耸菘讼诵送颂叟嗖嗽嗾搜擞溲瞍艘薮螋锼飕馊俗僳嗉塑夙宿愫涑溯稣簌粟素肃苏蔌觫诉谡速酥狻算蒜酸岁濉燧眭睢碎祟穗绥荽虽谇遂邃隋随隧髓孙损榫狲笋荪隼飧唆唢嗍嗦娑所桫梭琐睃索缩羧蓑锁他塌塔她它挞",
    "榻溻獭趿踏蹋遢铊闼鳎台太态抬汰泰炱肽胎苔薹跆邰酞钛鲐叹坍坛坦忐探摊昙檀毯滩潭炭痰瘫碳袒覃谈谭贪郯钽锬倘傥唐堂塘帑搪棠樘汤淌溏烫瑭糖羰耥膛螗螳趟躺醣铴镗饧啕套掏桃洮涛淘滔绦萄讨逃陶韬饕鼗忑忒慝特铽滕疼腾藤誊体倜剃剔啼嚏屉悌惕提替梯涕绨缇荑裼踢",
    "蹄逖醍锑题鹈填天忝恬掭殄添甜田畋腆舔阗佻挑条眺祧窕笤粜蜩跳迢髫鲦龆帖萜贴铁餮亭停厅听婷庭廷挺梃汀烃町艇莛葶蜓霆仝佟僮同嗵彤恸捅桐桶潼痛瞳砼童筒统茼通酮铜亠偷头投透钭骰兔凸吐图土堍屠徒涂秃突荼菟途酴钍团彖抟湍疃推煺腿蜕褪退颓吞屯暾氽臀豚饨乇佗",
    "唾坨妥庹托拓拖柝椭橐沱沲砣箨脱跎酡陀驮驼鸵鼍佤哇娃娲挖洼瓦腽蛙袜外崴歪万丸剜婉完宛弯惋挽晚湾烷玩琬畹皖碗纨绾脘腕芄菀蜿豌顽亡妄往忘惘旺望枉汪王网罔辋魍为伟伪位偎卫危味唯喂囗围圩委威娓尉尾嵬巍帏帷微惟慰未桅沩洧涠渭潍炜煨猥猬玮畏痿纬维胃艉苇萎",
    "葳蔚薇诿谓軎违逶闱隈韦韪魏鲔刎吻文汶温玟璺瘟稳紊纹蚊问闻阌雯嗡瓮翁蓊蕹倭卧幄我挝握斡沃涡渥硪窝肟莴蜗龌乌五仵伍侮兀务勿午吴吾呒呜唔圬坞妩婺寤屋巫庑忤怃悟戊捂无晤杌梧武毋污浯焐物牾痦舞芜芴蜈诬误迕邬鋈钨阢雾骛鹉鹜鼯习僖兮吸唏喜嘻夕奚媳嬉屣希席",
    "徙息悉惜戏昔晰曦析樨檄欷汐洗浠淅溪烯熄熙熹牺犀玺皙矽硒禊禧稀穸粞系细羲翕膝舄舾菥葸蓰蜥螅蟋袭西觋郗醯铣锡阋隙隰饩鼷下侠匣吓夏峡暇柙狎狭瑕瞎硖罅虾辖遐霞黠仙先冼县咸娴嫌宪岘弦掀显暹氙涎燹猃献现痫祆筅籼纤线羡腺舷苋莶藓蚬衔贤跣跹酰锨闲限险陷霰馅",
    "鲜鹇乡享像厢向响巷庠想橡湘相祥箱缃翔芗葙蟓襄详象镶项飨饷香骧鲞哓哮啸嚣孝宵小崤效晓枭枵校消淆潇硝笑筱箫绡肖萧逍销霄骁魈些亵偕写勰协卸屑廨懈挟携撷斜械楔榍榭歇泄泻渫瀣燮獬绁缬胁薤蝎蟹谐谢躞邂邪鞋信囟心忄忻新昕欣歆芯薪衅辛鑫锌馨兴刑型姓幸形性悻",
    "惺擤星杏猩硎腥荇荥行邢醒陉兄凶匈汹熊胸雄休修咻嗅岫庥朽溴秀绣羞袖貅锈馐髹鸺勖叙吁嘘墟婿序徐恤戌旭栩洫溆煦盱糈絮绪续胥蓄蓿虚许诩酗醑需须顼儇喧宣悬揎旋暄楦泫渲漩炫煊玄璇痃癣眩碹绚萱谖轩选铉镟削学泶穴薛血谑踅雪靴鳕勋埙寻峋巡巽徇循恂旬曛殉汛洵浔",
    "熏獯窨荀荨蕈薰训讯询迅逊醺驯鲟丫亚伢压吖呀哑垭娅岈崖押揠桠氩涯牙琊痖睚砑芽蚜衙讶轧迓雅鸦鸭严俨偃兖厌厣咽唁堰奄妍嫣宴岩崦延彦恹掩晏檐沿淹湮滟演炎烟焉焰焱燕琰盐眼研砚筵罨胭腌艳芫菸蜒衍言讠谚谳赝郾鄢酽闫阉阎雁颜餍验魇鼹仰佯养央徉怏恙扬杨样殃氧",
    "泱洋漾炀烊疡痒秧羊蛘阳鞅鸯吆咬夭妖姚尧崾幺徭摇曜杳爻珧瑶窈窑繇耀肴腰舀药要谣轺遥邀钥鳐鹞业也冶叶噎夜掖揶晔曳椰液烨爷耶腋谒邺野铘靥页一义乙亦亿以仪伊佚佾依倚刈劓医呓咦咿噫圯埸壹夷奕姨宜屹峄嶷已异弈弋彝役忆怡怿悒意懿抑挹揖旖易椅欹殪毅沂溢漪熠",
    "猗疑疫痍瘗癔益眙矣移绎缢羿翊翌翳翼肄胰臆舣艺苡薏蚁蜴衣衤裔议译诒诣谊贻轶迤逸遗邑酏钇铱镒镱颐饴驿黟印吟吲喑因垠堙夤姻寅尹廴引殷氤洇淫狺瘾胤茚茵荫蚓鄞铟银阴隐霪音饮嘤婴媵嬴应影撄映楹樱滢潆瀛瑛璎瘿盈硬缨罂膺英茔荧莹莺萤营萦蓥蝇赢迎郢颍颖鹦鹰哟",
    "唷佣俑勇咏喁墉壅庸恿慵拥永泳涌用甬痈臃蛹踊邕镛雍饔鳙优佑侑卣又友右呦囿宥尢尤幼幽忧悠攸有柚油游牖犹猷由疣莜莠莸蚰蚴蝣诱邮酉釉铀铕鱿黝鼬与予于伛余俞俣喻圄圉域妤妪娱宇寓屿峪嵛庾御愈愉愚揄於昱榆欤欲毓浴淤渔渝煜燠狱狳玉瑜瘀瘐盂禹禺窬窳竽纡羽聿肀",
    "育腴臾舁舆芋萸蓣虞蜮蝓裕觎誉语谀谕豫迂逾遇郁钰阈隅雨雩预饫馀驭鬻鱼鹆鹬龉元冤原员园圆垣垸塬媛怨愿掾援橼沅渊源爰猿瑗眢箢缘苑螈袁辕远院鸢鸳鼋刖岳悦曰月樾瀹粤约越跃钺阅龠云允匀孕恽愠昀晕殒氲熨狁筠纭耘芸蕴运郓郧酝陨韫韵匝咂咋拶杂砸仔再哉在宰崽栽",
    "灾甾载咱攒昝暂瓒簪糌赞趱錾奘脏臧葬赃驵凿唣噪早枣澡灶燥皂糟藻蚤躁造遭仄则啧帻择昃泽笮箦舴责赜迮贼怎谮增憎甑缯罾赠锃乍吒咤哳喳扎揸札柞栅楂榨渣炸痄眨砟蚱诈铡闸齄债宅寨摘斋瘵砦窄占展崭战搌斩旃栈毡沾湛盏瞻站粘绽蘸詹谵丈仉仗嫜嶂帐幛张彰掌杖樟涨漳",
    "獐璋瘴章胀蟑账鄣长障兆召啁找招昭棹沼照爪笊罩肇诏赵钊哲折摺柘浙着磔者蔗蛰蜇褶谪赭辄辙这遮锗鹧侦圳帧振斟朕枕桢榛浈珍甄畛疹真砧祯稹箴缜胗臻蓁诊贞赈轸针镇阵震鸩争峥征徵怔拯挣政整正狰症睁筝蒸证诤郑钲铮之侄值制卮只吱咫址埴夂峙帙帜彘志忮执指挚掷摭",
    "支旨智枝枳栀栉桎植止殖汁治滞炙痔痣直知祉祗秩稚窒絷纸织置职肢胝脂膣至致芝芷蛭蜘觯豸质贽趾跖踬踯轵轾郅酯陟雉骘鸷黹中仲众冢忠盅种终肿舯螽衷踵重钟锺周咒妯宙州帚昼洲皱籀粥纣绉肘胄舟荮诌轴酎骤丶主伫住侏助嘱拄朱杼柱株槠橥注洙渚潴炷烛煮猪珠疰瘃瞩祝",
    "竹竺筑箸翥舳苎茱著蛀蛛诛诸贮躅逐邾铢铸驻麈抓拽专啭撰砖篆赚转颛馔壮妆庄撞桩状装坠惴缀缒赘追锥隹骓准窀肫谆倬卓啄拙捉擢斫桌浊浞涿濯灼禚茁诼酌镯兹咨姊姿子字孜孳嵫恣梓淄渍滋滓眦秭笫籽粢紫缁耔自觜訾谘赀资趑辎锱髭鲻龇偬宗总棕粽纵综腙踪鬃奏揍楱诹走",
    "邹鄹陬驺鲰俎卒族祖租组诅足镞阻攥纂缵躜钻嘴最罪蕞醉尊撙樽遵鳟佐作做唑坐左座怍昨琢祚胙阼",
);


#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn entry(name: &str) -> SongEntry {
        SongEntry {
            name: name.to_owned(),
            path: PathBuf::from(name),
            is_folder: false,
            recency: 0,
        }
    }

    /// `names` in the name order for `priority`.
    fn sorted(names: &[&str], priority: u8) -> Vec<String> {
        let mut rows: Vec<SongEntry> = names.iter().map(|n| entry(n)).collect();
        rows.sort_by(|a, b| compare(a, b, priority).then_with(|| a.name.cmp(&b.name)));
        rows.into_iter().map(|e| e.name).collect()
    }

    #[test]
    fn chinese_names_order_by_their_pinyin_and_the_number_rule() {
        // 阿 (a) before 包 (bao); no number first, then the number ascending.
        assert_eq!(
            sorted(
                &["包包4.flm", "包包.flm", "包包2.flm", "包包1.flm", "阿神的工程.flm"],
                0
            ),
            ["阿神的工程.flm", "包包.flm", "包包1.flm", "包包2.flm", "包包4.flm"]
        );
        // A shared first letter refines by the pinyin: 牛 (niu) after 你 (ni)? no: ni before niu.
        assert_eq!(sorted(&["牛牛牛.flm", "你你你.flm"], 0), ["你你你.flm", "牛牛牛.flm"]);
    }

    #[test]
    fn letter_names_order_without_case_upper_first_and_the_number_rule() {
        assert_eq!(
            sorted(&["cmm", "abb", "b", "Abb", "Cbb"], 0),
            ["Abb", "abb", "b", "Cbb", "cmm"]
        );
        assert_eq!(sorted(&["abb2", "Abb1", "abb1"], 0), ["Abb1", "abb1", "abb2"]);
        // A name without a trailing number before all its numbered ones, the numbers ascending.
        assert_eq!(sorted(&["Bag2", "Bag1", "Bag"], 0), ["Bag", "Bag1", "Bag2"]);
    }

    #[test]
    fn symbol_names_come_first_and_keep_their_plain_byte_order() {
        // No number rule: @10 before @9 (byte order), a number rule would put 9 first.
        assert_eq!(
            sorted(&["@9", "~mm", "@10", "Abb", "包包"], 0),
            ["@10", "@9", "~mm", "Abb", "包包"]
        );
    }

    #[test]
    fn the_priority_switch_lifts_letters_or_chinese_above_symbols() {
        // Letters first: letters, symbols, Chinese.
        assert_eq!(
            sorted(&["Abb", "@mm", "牛牛牛"], LETTERS_FIRST),
            ["Abb", "@mm", "牛牛牛"]
        );
        // Chinese first: Chinese, symbols, letters.
        assert_eq!(
            sorted(
                &["amm", "Abb", "~mm", "@mm", "牛牛牛1", "牛牛牛"],
                CHINESE_FIRST
            ),
            ["牛牛牛", "牛牛牛1", "@mm", "~mm", "Abb", "amm"]
        );
    }
}
