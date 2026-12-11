use std::fs::OpenOptions;
use std::io::{self, Write};
use std::num::NonZeroU64;
use std::thread;
use std::time::{Duration, Instant};

use clap::Parser;
use protocol::{ImuFusion, TelemetryFrame};

const TICK: Duration = Duration::from_millis(1);
const REPORT_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Parser)]
struct Args {
    /// Device to write frames to, e.g. one end of a socat pty pair.
    #[arg(long)]
    port: String,

    /// Frames per second.
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..))]
    rate: u64,

    /// Skip a sequence number every N frames.
    #[arg(long)]
    gap_every: Option<NonZeroU64>,

    /// Corrupt every Nth frame so it fails to decode.
    #[arg(long)]
    corrupt_every: Option<NonZeroU64>,

    /// Stop after this many seconds. Runs until interrupted otherwise.
    #[arg(long)]
    duration: Option<u64>,
}

struct Generator {
    rate: u64,
    gap_every: Option<NonZeroU64>,
    corrupt_every: Option<NonZeroU64>,
    seq: u32,
    sent: u64,
}

impl Generator {
    fn new(rate: u64, gap_every: Option<NonZeroU64>, corrupt_every: Option<NonZeroU64>) -> Self {
        Self {
            rate,
            gap_every,
            corrupt_every,
            seq: 0,
            sent: 0,
        }
    }

    fn next_frame(&mut self, out: &mut Vec<u8>) {
        let uptime_ms = self.sent * 1000 / self.rate;
        self.sent += 1;
        self.seq = self.seq.wrapping_add(1);
        if every(self.gap_every, self.sent) {
            self.seq = self.seq.wrapping_add(1);
        }

        let t = uptime_ms as f32 / 1000.0;
        let imu = ImuFusion {
            roll: t.sin(),
            pitch: t.cos(),
            yaw: t % core::f32::consts::TAU,
        };
        let mut bytes = TelemetryFrame::new(self.seq, uptime_ms, imu)
            .encode()
            .expect("frame fits the encode buffer");
        if every(self.corrupt_every, self.sent) {
            // Never 0x00, which would split the frame at the deframer.
            let i = bytes.len() / 2;
            bytes[i] = bytes[i].wrapping_add(1).max(1);
        }
        out.extend_from_slice(&bytes);
    }
}

fn every(n: Option<NonZeroU64>, count: u64) -> bool {
    n.is_some_and(|n| count.is_multiple_of(n.get()))
}

fn main() -> io::Result<()> {
    let args = Args::parse();
    let mut port = OpenOptions::new().write(true).open(&args.port)?;
    let mut generator = Generator::new(args.rate, args.gap_every, args.corrupt_every);

    let start = Instant::now();
    let deadline = args.duration.map(|s| start + Duration::from_secs(s));
    let mut last_report = start;
    let mut reported = 0;
    let mut buf = Vec::new();

    loop {
        let now = Instant::now();
        if deadline.is_some_and(|d| now >= d) {
            break;
        }

        let due = ((now - start).as_secs_f64() * args.rate as f64) as u64;
        buf.clear();
        while generator.sent < due {
            generator.next_frame(&mut buf);
        }
        port.write_all(&buf)?;

        if now - last_report >= REPORT_INTERVAL {
            let rate = (generator.sent - reported) as f64 / (now - last_report).as_secs_f64();
            eprintln!("{rate:.0} frames/s, {} sent", generator.sent);
            last_report = now;
            reported = generator.sent;
        }
        thread::sleep(TICK);
    }

    eprintln!(
        "Sent {} frames in {:.1} s (last seq {})",
        generator.sent,
        start.elapsed().as_secs_f64(),
        generator.seq
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use protocol::ProtocolError;

    use super::*;

    fn decode_all(stream: &[u8]) -> Vec<Result<TelemetryFrame, ProtocolError>> {
        stream
            .split_inclusive(|&b| b == 0)
            .map(|frame| TelemetryFrame::decode(&mut frame.to_vec()))
            .collect()
    }

    #[test]
    fn emits_consecutive_decodable_frames() {
        let mut generator = Generator::new(100, None, None);
        let mut stream = Vec::new();
        for _ in 0..5 {
            generator.next_frame(&mut stream);
        }

        let frames: Vec<_> = decode_all(&stream).into_iter().map(Result::unwrap).collect();
        let seqs: Vec<_> = frames.iter().map(|f| f.seq.0).collect();
        let uptimes: Vec<_> = frames.iter().map(|f| f.uptime_ms).collect();
        assert_eq!(seqs, [1, 2, 3, 4, 5]);
        assert_eq!(uptimes, [0, 10, 20, 30, 40]);
    }

    #[test]
    fn skips_a_seq_every_n_frames() {
        let mut generator = Generator::new(10, NonZeroU64::new(3), None);
        let mut stream = Vec::new();
        for _ in 0..6 {
            generator.next_frame(&mut stream);
        }

        let seqs: Vec<_> = decode_all(&stream).into_iter().map(|f| f.unwrap().seq.0).collect();
        assert_eq!(seqs, [1, 2, 4, 5, 6, 8]);
    }

    #[test]
    fn corrupt_frames_fail_without_breaking_framing() {
        let mut generator = Generator::new(10, None, NonZeroU64::new(2));
        let mut stream = Vec::new();
        for _ in 0..1000 {
            generator.next_frame(&mut stream);
        }

        let results = decode_all(&stream);
        assert_eq!(results.len(), 1000);
        for (i, result) in results.iter().enumerate() {
            assert_eq!(result.is_err(), i % 2 == 1, "frame {i}: {result:?}");
        }
    }
}
