//
//  ScreenCaptureHandler.swift
//  GhostSovereignScreenCapture
//
//  Created for Ghost Sovereign screen sharing via ReplayKit.
//

import Foundation
import ReplayKit
import WebRTC

@objc public class ScreenCaptureHandler: NSObject, RPBroadcastHandler {
    
    private var broadcastController: RPBroadcastController?
    private var videoCapturer: RTCVideoCapturer?
    private var peerConnection: RTCPeerConnection?
    private var localVideoTrack: RTCVideoTrack?
    private var isBroadcasting = false
    
    public static let shared = ScreenCaptureHandler()
    
    private override init() {
        super.init()
    }
    
    // MARK: - RPBroadcastHandler
    
    public func broadcastStarted(with setupInfo: [String : NSObject]?) {
        NSLog("GhostScreenCapture: Broadcast started")
        isBroadcasting = true
        
        // Initialize WebRTC capturer
        setupVideoCapturer()
    }
    
    public func broadcastPaused() {
        NSLog("GhostScreenCapture: Broadcast paused")
        // Handle pause if needed
    }
    
    public func broadcastResumed() {
        NSLog("GhostScreenCapture: Broadcast resumed")
        // Handle resume if needed
    }
    
    public func broadcastFinished() {
        NSLog("GhostScreenCapture: Broadcast finished")
        isBroadcasting = false
        cleanup()
    }
    
    public func processSampleBuffer(_ sampleBuffer: CMSampleBuffer, with sampleBufferType: RPSampleBufferType) {
        guard isBroadcasting, let videoCapturer = videoCapturer else { return }
        
        switch sampleBufferType {
        case .video:
            processVideoSampleBuffer(sampleBuffer)
        case .audioApp, .audioMic:
            // Audio handled separately if needed
            break
        @unknown default:
            break
        }
    }
    
    // MARK: - Video Capture
    
    private func setupVideoCapturer() {
        // Create a custom video capturer that receives frames from ReplayKit
        videoCapturer = RTCVideoCapturer(delegate: ScreenVideoCapturerDelegate(handler: self))
    }
    
    private func processVideoSampleBuffer(_ sampleBuffer: CMSampleBuffer) {
        guard let imageBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let presentationTime = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        let timeStampNs = Int64(presentationTime.seconds * 1_000_000_000)
        
        // Create RTCVideoFrame from CVPixelBuffer
        let rtcFrame = RTCVideoFrame(
            buffer: RTCCVPixelBuffer(pixelBuffer: imageBuffer),
            rotation: ._0,
            timeStampNs: timeStampNs
        )
        
        // Deliver frame to capturer
        (videoCapturer?.delegate as? ScreenVideoCapturerDelegate)?.capturer(videoCapturer!, didCapture: rtcFrame)
    }
    
    // MARK: - WebRTC Integration
    
    public func createLocalVideoTrack() -> RTCVideoTrack? {
        guard let videoCapturer = videoCapturer else { return nil }
        let videoSource = RTCPeerConnectionFactory.shared().videoSource(with: videoCapturer)
        localVideoTrack = RTCPeerConnectionFactory.shared().videoTrack(with: videoSource, trackId: "screenTrack")
        return localVideoTrack
    }
    
    public func setPeerConnection(_ pc: RTCPeerConnection) {
        self.peerConnection = pc
    }
    
    private func cleanup() {
        videoCapturer = nil
        localVideoTrack = nil
        peerConnection = nil
    }
}

// MARK: - Video Capturer Delegate

class ScreenVideoCapturerDelegate: NSObject, RTCVideoCapturerDelegate {
    weak var handler: ScreenCaptureHandler?
    
    init(handler: ScreenCaptureHandler) {
        self.handler = handler
    }
    
    func capturer(_ capturer: RTCVideoCapturer, didCapture frame: RTCVideoFrame) {
        // Frame is delivered to WebRTC pipeline automatically
    }
    
    func capturer(_ capturer: RTCVideoCapturer, didChangeCaptureSize width: Int32, height: Int32) {
        NSLog("GhostScreenCapture: Capture size changed to \(width)x\(height)")
    }
}