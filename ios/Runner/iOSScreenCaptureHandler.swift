//
//  iOSScreenCaptureHandler.swift
//  GhostSovereign
//
//  Handles receiving screen capture frames from the Broadcast Extension
//  and feeding them to WebRTC via a custom VideoCapturer.
//

import Foundation
import ReplayKit
import WebRTC
import IOSurface
import CoreVideo

@objc public class iOSScreenCaptureHandler: NSObject {
    
    public static let shared = iOSScreenCaptureHandler()
    
    private var videoCapturer: RTCVideoCapturer?
    private var peerConnection: RTCPeerConnection?
    private var localVideoTrack: RTCVideoTrack?
    private var isReceivingFrames = false
    private var frameObserver: NSObjectProtocol?
    private var audioObserver: NSObjectProtocol?
    private var finishedObserver: NSObjectProtocol?
    
    private override init() {
        super.init()
        setupNotificationObservers()
    }
    
    private func setupNotificationObservers() {
        let center = CFNotificationCenterGetDarwinNotifyCenter()
        
        // Frame available notification
        let frameName = "com.ghost.ghost_sovereign.screen_capture.frame" as CFString
        frameObserver = CFNotificationCenterAddObserver(
            center,
            nil,
            { _, _, name, _, userInfo in
                iOSScreenCaptureHandler.shared.handleFrameNotification(userInfo: userInfo as? [String: Any])
            },
            frameName,
            nil,
            .deliverImmediately
        )
        
        // Audio notification
        let audioName = "com.ghost.ghost_sovereign.screen_capture.audio" as CFString
        audioObserver = CFNotificationCenterAddObserver(
            center,
            nil,
            { _, _, name, _, userInfo in
                iOSScreenCaptureHandler.shared.handleAudioNotification(userInfo: userInfo as? [String: Any])
            },
            audioName,
            nil,
            .deliverImmediately
        )
        
        // Broadcast finished
        let finishedName = "com.ghost.ghost_sovereign.screen_capture.finished" as CFString
        finishedObserver = CFNotificationCenterAddObserver(
            center,
            nil,
            { _, _, name, _, _ in
                iOSScreenCaptureHandler.shared.handleBroadcastFinished()
            },
            finishedName,
            nil,
            .deliverImmediately
        )
        
        // Broadcast started
        let startedName = "com.ghost.ghost_sovereign.screen_capture.started" as CFString
        CFNotificationCenterAddObserver(
            center,
            nil,
            { _, _, name, _, _ in
                iOSScreenCaptureHandler.shared.handleBroadcastStarted()
            },
            startedName,
            nil,
            .deliverImmediately
        )
    }
    
    private func handleBroadcastStarted() {
        NSLog("iOSScreenCaptureHandler: Broadcast started")
        isReceivingFrames = true
        setupVideoCapturer()
    }
    
    private func handleBroadcastFinished() {
        NSLog("iOSScreenCaptureHandler: Broadcast finished")
        isReceivingFrames = false
        cleanup()
    }
    
    private func handleFrameNotification(userInfo: [String: Any]?) {
        guard isReceivingFrames,
              let userInfo = userInfo,
              let width = userInfo["width"] as? Int,
              let height = userInfo["height"] as? Int,
              let timestamp = userInfo["timestamp"] as? Double else { return }
        
        // The actual pixel buffer needs to be retrieved from shared memory
        // For now, we create a placeholder frame
        // In production, use IOSurface or shared memory to pass the actual CVPixelBuffer
        
        // Create a texture-based frame (requires the pixel buffer from the extension)
        // This is a simplified implementation
        deliverFrameToWebRTC(width: width, height: height, timestampNs: Int64(timestamp))
    }
    
    private func handleAudioNotification(userInfo: [String: Any]?) {
        // Handle audio frames if needed
        // Would require custom audio capturer integration
    }
    
    private func setupVideoCapturer() {
        // Create custom video capturer that will receive frames from broadcast extension
        videoCapturer = RTCVideoCapturer(delegate: iOSVideoCapturerDelegate(handler: self))
    }
    
    private func deliverFrameToWebRTC(width: Int, height: Int, timestampNs: Int64) {
        guard let capturer = videoCapturer else { return }
        
        // In a real implementation, we would:
        // 1. Get the CVPixelBuffer from shared memory/IOSurface
        // 2. Create RTCCVPixelBuffer from it
        // 3. Create RTCVideoFrame and deliver to capturer
        
        // For now, this is a placeholder - the actual frame delivery
        // requires the Broadcast Extension to share the CVPixelBuffer
        // via IOSurface or similar mechanism
        
        let delegate = capturer.delegate as? iOSVideoCapturerDelegate
        delegate?.capturer(capturer, didChangeCaptureSize: Int32(width), height: Int32(height))
    }
    
    // MARK: - Public API
    
    public func createLocalVideoTrack() -> RTCVideoTrack? {
        guard let videoCapturer = videoCapturer else { return nil }
        let videoSource = RTCPeerConnectionFactory.shared().videoSource(with: videoCapturer)
        localVideoTrack = RTCPeerConnectionFactory.shared().videoTrack(with: videoSource, trackId: "screenTrack")
        return localVideoTrack
    }
    
    public func setPeerConnection(_ pc: RTCPeerConnection) {
        self.peerConnection = pc
    }
    
    public func isActive() -> Bool {
        return isReceivingFrames
    }
    
    private func cleanup() {
        videoCapturer = nil
        localVideoTrack = nil
        peerConnection = nil
    }
    
    deinit {
        if let observer = frameObserver {
            CFNotificationCenterRemoveObserver(CFNotificationCenterGetDarwinNotifyCenter(), observer, nil, nil)
        }
        if let observer = audioObserver {
            CFNotificationCenterRemoveObserver(CFNotificationCenterGetDarwinNotifyCenter(), observer, nil, nil)
        }
        if let observer = finishedObserver {
            CFNotificationCenterRemoveObserver(CFNotificationCenterGetDarwinNotifyCenter(), observer, nil, nil)
        }
    }
}

// MARK: - Video Capturer Delegate

class iOSVideoCapturerDelegate: NSObject, RTCVideoCapturerDelegate {
    weak var handler: iOSScreenCaptureHandler?
    
    init(handler: iOSScreenCaptureHandler) {
        self.handler = handler
    }
    
    func capturer(_ capturer: RTCVideoCapturer, didCapture frame: RTCVideoFrame) {
        // Frame delivered to WebRTC pipeline
    }
    
    func capturer(_ capturer: RTCVideoCapturer, didChangeCaptureSize width: Int32, height: Int32) {
        NSLog("iOSScreenCaptureHandler: Capture size changed to \(width)x\(height)")
    }
}