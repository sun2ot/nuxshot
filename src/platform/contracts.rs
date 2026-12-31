#![allow(unused_imports)]

//! Compatibility re-exports for the platform contract layer.

pub use super::core::*;
#[cfg(target_os = "linux")]
pub use super::host::PlatformServices;
pub use super::sdk::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::plugins::CapabilityGrant;

    struct RecordingCapture {
        request: std::sync::Mutex<Option<CaptureRequest>>,
    }

    impl CaptureProvider for RecordingCapture {
        fn id(&self) -> &'static str {
            "test-capture"
        }

        fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
            Ok(Vec::new())
        }

        fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
            *self.request.lock().expect("recording lock") = Some(request);
            Ok(CapturedFrame {
                pixels: PixelBuffer::new(2, 1, vec![0; 8])?,
                origin: Point::default(),
                scale: 1.,
                source: "test".into(),
                damage: None,
            })
        }
    }

    #[test]
    fn pixel_buffer_rejects_truncated_payloads() {
        assert_eq!(
            PixelBuffer::new(2, 2, vec![0; 15]).unwrap_err(),
            PlatformError::InvalidData("pixel buffer length mismatch")
        );
    }

    #[test]
    fn pixel_buffer_crop_preserves_row_order() {
        let frame = PixelBuffer::new(
            3,
            2,
            vec![
                1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 0, 255, 4, 0, 0, 255, 5, 0, 0, 255, 6, 0, 0, 255,
            ],
        )
        .unwrap();
        let cropped = frame.crop(1, 0, 2, 2).unwrap();
        assert_eq!(
            cropped.rgba,
            vec![2, 0, 0, 255, 3, 0, 0, 255, 5, 0, 0, 255, 6, 0, 0, 255]
        );
    }

    #[test]
    fn capture_provider_contract_preserves_request_and_frame_invariants() {
        let provider = RecordingCapture {
            request: std::sync::Mutex::new(None),
        };
        let request = CaptureRequest {
            target: CaptureTarget::Area(Rect {
                x: 4.,
                y: 8.,
                w: 120.,
                h: 80.,
            }),
            include_cursor: true,
            include_decoration: false,
        };
        let frame = provider.capture(request.clone()).unwrap();
        assert_eq!(*provider.request.lock().unwrap(), Some(request));
        assert_eq!(frame.pixels.rgba.len(), 8);
        assert_eq!(frame.pixels.width * frame.pixels.height * 4, 8);
        assert_eq!(frame.pixels.stride, 8);
        assert_eq!(frame.pixels.format, PixelFormat::Rgba8888);
        assert!(frame.scale.is_finite() && frame.scale > 0.);
    }

    #[test]
    fn pixel_buffer_pool_reuses_free_allocations_without_exceeding_capacity() {
        let mut pool = PixelBufferPool::new(1);
        let first = pool.acquire(8, 4).unwrap();
        let capacity = first.rgba.capacity();
        pool.release(first);
        assert_eq!(pool.available(), 1);

        let second = pool.acquire(8, 4).unwrap();
        assert!(second.rgba.capacity() >= capacity);
        pool.release(second);
        pool.release(PixelBuffer::new(1, 1, vec![0; 4]).unwrap());
        assert_eq!(pool.available(), 1);
    }

    struct SequenceCapture {
        id: &'static str,
        frames: std::sync::Mutex<Vec<Result<CapturedFrame, PlatformError>>>,
    }

    impl CaptureProvider for SequenceCapture {
        fn id(&self) -> &'static str {
            self.id
        }

        fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
            Ok(Vec::new())
        }

        fn capture(&self, _request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
            self.frames.lock().expect("sequence capture lock").remove(0)
        }
    }

    fn contract_frame(width: u32, height: u32, source: &str) -> CapturedFrame {
        CapturedFrame {
            pixels: PixelBuffer::new(
                width,
                height,
                vec![0; PixelBuffer::required_bytes(width, height).unwrap()],
            )
            .unwrap(),
            origin: Point::default(),
            scale: 1.,
            source: source.into(),
            damage: None,
        }
    }

    #[test]
    fn capture_contract_pins_provider_after_first_success_and_reports_failure() {
        let service = super::super::host::CaptureService::from_provider(
            Box::new(SequenceCapture {
                id: "primary",
                frames: std::sync::Mutex::new(vec![
                    Ok(contract_frame(2, 2, "primary")),
                    Err(PlatformError::Unavailable("simulated disconnect".into())),
                ]),
            }),
            CapabilityGrant::allow([Capability::ScreenCapture]),
            super::super::host::BackendSelection {
                id: "primary",
                reason: "contract test",
                caps: BackendCaps::empty(),
            },
        );
        let mut session = super::super::host::CaptureSession::new(&service);
        let area = super::super::host::CaptureAction::Area(Rect {
            x: 0.,
            y: 0.,
            w: 2.,
            h: 2.,
        });
        assert_eq!(session.capture(area.clone()).unwrap().source, "primary");
        let error = session.capture(area).unwrap_err().to_string();
        assert!(error.contains("稳定截图 provider primary 失败"));
        assert_eq!(session.metrics().samples, 1);
        assert_eq!(session.metrics().failed_samples, 1);
    }

    #[test]
    fn capture_contract_accepts_dimension_change_as_provider_data_for_stitcher() {
        let provider = SequenceCapture {
            id: "dimension-changing",
            frames: std::sync::Mutex::new(vec![
                Ok(contract_frame(2, 2, "first")),
                Ok(contract_frame(3, 2, "resized")),
            ]),
        };
        let request = CaptureRequest {
            target: CaptureTarget::Desktop,
            include_cursor: false,
            include_decoration: false,
        };
        assert_eq!(provider.capture(request.clone()).unwrap().pixels.width, 2);
        assert_eq!(provider.capture(request).unwrap().pixels.width, 3);
    }
}
