use switchly_rules::timing::*;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut reference = None;
    for path in std::env::args().skip(1) {
        let mut series = Series::default();
        for line in std::fs::read_to_string(&path)?.lines() {
            if series.len() == 65536 {
                return Err("Слишком длинная серия".into());
            }
            series.record(line.trim().parse()?);
        }
        let stats = series.summary().ok_or("Нет измерений")?;
        let delta = difference(*reference.get_or_insert(stats), stats);
        println!(
            "{path}: n={} [p50,p95,p99,max] µs={stats:?} Δ={delta:?}",
            series.len()
        );
    }
    Ok(())
}
