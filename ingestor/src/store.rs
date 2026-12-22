use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::postgres::PgPoolOptions;
use sqlx::{FromRow, PgPool};

use crate::serial::Received;

#[derive(Debug, Serialize, FromRow)]
pub struct StoredFrame {
    pub seq: i64,
    pub uptime_ms: i64,
    pub received_at: DateTime<Utc>,
    pub roll: f32,
    pub pitch: f32,
    pub yaw: f32,
}

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
}

impl Store {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        let pool = PgPoolOptions::new()
            .test_before_acquire(false)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        sqlx::migrate!().run(&pool).await?;
        Ok(Self::new(pool))
    }

    pub async fn latest(&self) -> Result<Option<StoredFrame>, sqlx::Error> {
        // Frames decoded from one serial read share `received_at`, so `seq` breaks the tie.
        sqlx::query_as(
            "SELECT seq, uptime_ms, received_at, roll, pitch, yaw FROM telemetry_frames
             ORDER BY received_at DESC, seq DESC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
    }

    #[cfg(test)]
    pub async fn insert(&self, received: &Received) -> Result<(), sqlx::Error> {
        let frame = &received.frame;
        sqlx::query(
            "INSERT INTO telemetry_frames (seq, uptime_ms, received_at, roll, pitch, yaw)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(i64::from(frame.seq.0))
        .bind(frame.uptime_ms as i64)
        .bind(DateTime::<Utc>::from(received.received_at))
        .bind(frame.imu.roll)
        .bind(frame.imu.pitch)
        .bind(frame.imu.yaw)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn insert_batch(&self, batch: &[Received]) -> Result<(), sqlx::Error> {
        let mut seq = Vec::with_capacity(batch.len());
        let mut uptime_ms = Vec::with_capacity(batch.len());
        let mut received_at = Vec::with_capacity(batch.len());
        let mut roll = Vec::with_capacity(batch.len());
        let mut pitch = Vec::with_capacity(batch.len());
        let mut yaw = Vec::with_capacity(batch.len());
        for received in batch {
            let frame = &received.frame;
            seq.push(i64::from(frame.seq.0));
            uptime_ms.push(frame.uptime_ms as i64);
            received_at.push(DateTime::<Utc>::from(received.received_at));
            roll.push(frame.imu.roll);
            pitch.push(frame.imu.pitch);
            yaw.push(frame.imu.yaw);
        }
        sqlx::query(
            "INSERT INTO telemetry_frames (seq, uptime_ms, received_at, roll, pitch, yaw)
             SELECT * FROM UNNEST($1::int8[], $2::int8[], $3::timestamptz[], $4::float4[], $5::float4[], $6::float4[])",
        )
        .bind(seq)
        .bind(uptime_ms)
        .bind(received_at)
        .bind(roll)
        .bind(pitch)
        .bind(yaw)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use protocol::{ImuFusion, TelemetryFrame};

    use super::*;

    #[sqlx::test]
    #[ignore = "needs Postgres at DATABASE_URL"]
    async fn inserts_frame(pool: PgPool) {
        let store = Store { pool: pool.clone() };
        let received = Received {
            received_at: SystemTime::now(),
            frame: TelemetryFrame::new(
                7,
                700,
                ImuFusion {
                    roll: 0.1,
                    pitch: 0.2,
                    yaw: 0.3,
                },
            ),
        };

        store.insert(&received).await.expect("insert");

        let (seq, uptime_ms, yaw): (i64, i64, f32) =
            sqlx::query_as("SELECT seq, uptime_ms, yaw FROM telemetry_frames")
                .fetch_one(&pool)
                .await
                .expect("select");
        assert_eq!((seq, uptime_ms, yaw), (7, 700, 0.3));
    }

    #[sqlx::test]
    #[ignore = "needs Postgres at DATABASE_URL"]
    async fn inserts_batch(pool: PgPool) {
        let store = Store { pool: pool.clone() };
        let batch: Vec<_> = [7, 8]
            .into_iter()
            .map(|seq| Received {
                received_at: SystemTime::now(),
                frame: TelemetryFrame::new(
                    seq,
                    seq as u64 * 100,
                    ImuFusion {
                        roll: 0.1,
                        pitch: 0.2,
                        yaw: 0.3,
                    },
                ),
            })
            .collect();

        store.insert_batch(&batch).await.expect("insert");

        let rows: Vec<(i64, i64, f32)> =
            sqlx::query_as("SELECT seq, uptime_ms, yaw FROM telemetry_frames ORDER BY seq")
                .fetch_all(&pool)
                .await
                .expect("select");
        assert_eq!(rows, vec![(7, 700, 0.3), (8, 800, 0.3)]);
    }
}
