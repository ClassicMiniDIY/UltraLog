//! Parallel line parsing with bounded memory, for parsers that read one record
//! per line (Haltech, Locomotive).
//!
//! The lines are cut into chunks of at most [`CHUNK_LINES`] lines and
//! [`CHUNK_VALUES`] values. One batch of chunks (two per worker thread) is
//! parsed in parallel, then handed to a sequential sink in file order, then
//! dropped before the next batch starts. Only one batch of parsed values exists
//! at a time: at most `CHUNK_VALUES × size_of::<T>() × 2 × threads` (about 29 MB
//! for `Option<f64>` on 18 threads), whatever the log's width, so a parse holds
//! the finished columns plus that, not a second copy of the whole file.

use rayon::prelude::*;

/// Most lines per parallel work item.
pub(crate) const CHUNK_LINES: usize = 512;

/// Most values per parallel work item; a wide log gets fewer lines per chunk.
pub(crate) const CHUNK_VALUES: usize = 512 * 100;

/// Chunks per worker thread in one batch.
const CHUNKS_PER_THREAD: usize = 2;

/// The parsed records of one chunk, flat: record `i` is `values[ends[i-1]..ends[i]]`.
struct Chunk<T> {
    times: Vec<f64>,
    ends: Vec<usize>,
    values: Vec<T>,
}

/// Parse `lines` in parallel and feed every record to `sink` in file order.
///
/// `parse` appends one record's values to the buffer and returns its timestamp,
/// or returns `None` to skip the line (anything it appended is discarded).
/// `sink` gets the timestamp and the record's values. `values_per_line` is the
/// expected record width (the channel count); it sizes the chunks.
pub(crate) fn parse_lines<T, P, S>(lines: &[&str], values_per_line: usize, parse: P, mut sink: S)
where
    T: Send,
    P: Fn(&str, &mut Vec<T>) -> Option<f64> + Sync,
    S: FnMut(f64, &[T]),
{
    let width = values_per_line.max(1);
    let chunk_lines = (CHUNK_VALUES / width).clamp(1, CHUNK_LINES);
    let batch = chunk_lines * CHUNKS_PER_THREAD * rayon::current_num_threads().max(1);
    for batch_lines in lines.chunks(batch) {
        let chunks: Vec<Chunk<T>> = batch_lines
            .par_chunks(chunk_lines)
            .map(|chunk| {
                let mut out = Chunk {
                    times: Vec::with_capacity(chunk.len()),
                    ends: Vec::with_capacity(chunk.len()),
                    values: Vec::with_capacity(chunk.len() * width),
                };
                for line in chunk {
                    let start = out.values.len();
                    match parse(line, &mut out.values) {
                        Some(t) => {
                            out.times.push(t);
                            out.ends.push(out.values.len());
                        }
                        None => out.values.truncate(start),
                    }
                }
                out
            })
            .collect();
        for chunk in chunks {
            let mut start = 0;
            for (&t, &end) in chunk.times.iter().zip(&chunk.ends) {
                sink(t, &chunk.values[start..end]);
                start = end;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_arrive_in_file_order_across_chunks_and_batches() {
        let text: Vec<String> = (0..3 * CHUNK_LINES * CHUNKS_PER_THREAD * 4 + 7)
            .map(|i| {
                if i % 5 == 3 {
                    "skip".into()
                } else {
                    format!("{i},{}", i * 2)
                }
            })
            .collect();
        let lines: Vec<&str> = text.iter().map(String::as_str).collect();
        let mut seen = Vec::new();
        parse_lines(
            &lines,
            1,
            |line, out: &mut Vec<u64>| {
                let mut f = line.split(',');
                let t: f64 = f.next()?.parse().ok()?;
                out.extend(f.map(|v| v.parse::<u64>().unwrap()));
                Some(t)
            },
            |t, v| seen.push((t as u64, v.to_vec())),
        );
        let expected: Vec<(u64, Vec<u64>)> = (0..lines.len() as u64)
            .filter(|i| i % 5 != 3)
            .map(|i| (i, vec![i * 2]))
            .collect();
        assert_eq!(seen, expected);
    }

    #[test]
    fn a_skipped_line_leaves_no_values_behind() {
        let lines = ["1,10", "bad,99,98", "2,20"];
        let mut seen = Vec::new();
        parse_lines(
            &lines,
            1,
            |line, out: &mut Vec<f64>| {
                let mut f = line.split(',');
                let first = f.next()?;
                out.extend(f.map(|v| v.parse::<f64>().unwrap()));
                first.parse().ok()
            },
            |t, v| seen.push((t, v.to_vec())),
        );
        assert_eq!(seen, vec![(1.0, vec![10.0]), (2.0, vec![20.0])]);
    }
}
