use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use engine::predictor::{LanguagePack, Predictor};
use engine::{Config, Input, Language, Session};

struct CountingAllocator;

static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            LIVE_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
        LIVE_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const ENGLISH: &[&str] = &[
    "Hello team, I wanted to remind everyone about tomorrow's meeting. Please bring your laptops because we will review the project schedule and discuss the budget.",
    "Hi Michael, thank you for your email and the invitation to speak at the conference next month. I will be happy to join the panel and prepare a few slides.",
    "I am writing to confirm our appointment on Monday morning. If anything changes, please let me know as soon as possible.",
];

const AZERBAIJANI: &[&str] = &[
    "Salam, ümid edirəm ki, hər şey yaxşıdır. Sabah saat onda keçiriləcək görüş barədə xatırlatmaq istəyirəm. Zəhmət olmasa, layihənin son vəziyyəti haqqında qısa məlumat hazırlayın.",
    "Hörmətli müəllim, dərs cədvəlində olan dəyişiklik barədə məlumat almaq istəyirdim. Növbəti həftə imtahan olacaqmı?",
    "Dostum, bu gün işdə çox məşğul idim, ona görə də zəngə cavab verə bilmədim. Axşam evdə olacağam, istəsən görüşək.",
];

const DEFAULT_SOAK_KEYS: usize = 200_000;
const SOAK_CHECKPOINTS: usize = 5;

fn live_mib() -> f64 {
    LIVE_BYTES.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0)
}

fn type_key(session: &mut Session, input: Input) {
    black_box(session.handle(input));
    if session.needs_field_check() {
        session.confirm_field();
    }
    black_box(session.can_offer_on_request());
}

fn inputs(lines: &[&str]) -> Vec<Input> {
    lines
        .iter()
        .flat_map(|line| line.chars().map(Input::Char).chain([Input::Enter]))
        .collect()
}

fn percentile(sorted: &[Duration], fraction: f64) -> f64 {
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    sorted[index].as_secs_f64() * 1000.0
}

fn measure_latency(session: &mut Session, label: &str, lines: &[&str]) {
    let mut samples: Vec<Duration> = inputs(lines)
        .into_iter()
        .cycle()
        .take(5_000)
        .map(|input| {
            let started = Instant::now();
            type_key(session, input);
            started.elapsed()
        })
        .collect();
    samples.sort_unstable();
    println!(
        "{label}: median {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, max {:.2} ms per key",
        percentile(&samples, 0.5),
        percentile(&samples, 0.95),
        percentile(&samples, 0.99),
        percentile(&samples, 1.0),
    );
}

fn main() {
    let soak_keys = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_SOAK_KEYS);
    let config = Config {
        languages: vec![Language::ENGLISH, Language::AZERBAIJANI],
        ..Config::default()
    };

    let started = Instant::now();
    let pack = LanguagePack::parse(
        include_str!("../../predictor/data/az/words.txt"),
        None,
        Some(include_bytes!("../../predictor/data/az/nwp.bin")),
        Some(include_str!("../../predictor/data/az/rules.txt")),
    );
    Language::AZERBAIJANI.install(pack.expect("the bundled pack parses"));
    let predictor = Predictor::new(config.predictor_config());
    println!(
        "load: {:.0} ms, {:.1} MiB live heap",
        started.elapsed().as_secs_f64() * 1000.0,
        live_mib()
    );

    let mut session = Session::new(predictor, config.learn);
    measure_latency(&mut session, "English", ENGLISH);
    measure_latency(&mut session, "Azerbaijani", AZERBAIJANI);

    let text = inputs(&[ENGLISH, AZERBAIJANI].concat());
    let per_checkpoint = (soak_keys / SOAK_CHECKPOINTS).max(1);
    let started = Instant::now();
    let mut keys = text.iter().copied().cycle();
    println!("soak: start {:.2} MiB", live_mib());
    for checkpoint in 1..=SOAK_CHECKPOINTS {
        for input in keys.by_ref().take(per_checkpoint) {
            type_key(&mut session, input);
        }
        println!(
            "soak: {} keys, {:.2} MiB, {} words, {:.0} s",
            checkpoint * per_checkpoint,
            live_mib(),
            session.predictor().model().vocabulary_size(),
            started.elapsed().as_secs_f64()
        );
    }
}
