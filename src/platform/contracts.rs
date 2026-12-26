#![allow(unused_imports)]

//! Compatibility re-exports for the platform contract layer.

pub use super::core::*;
#[cfg(target_os = "linux")]
pub use super::host::PlatformServices;
pub use super::sdk::*;

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(frame.scale.is_finite() && frame.scale > 0.);
    }
}
