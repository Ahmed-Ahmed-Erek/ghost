//
//  SampleHandler.swift
//  GhostScreenCaptureExtension
//
//  Broadcast Upload Extension for Ghost Sovereign screen sharing.
//  This extension runs in a separate process and captures screen content via ReplayKit.
//

import ReplayKit
import Foundation
import CoreMedia

class SampleHandler: RPBroadcastSampleHandler {
    
    private var isSetupComplete = false
    private var frameCount = 0
    private let frameQueue = DispatchQueue(label: "com.ghost.ghost_sovereign.frameQueue")
    
    override func broadcastStarted(withSetupInfo setupInfo: [String : NSObject]?) {
        NSLog("GhostScreenCaptureExtension: Broadcast started")
        
        // Extract configuration from setupInfo
        if let config = setupInfo {
            if let urlString = config["broadcastURL"] as? String,
               let url = URL(string: urlString) {
                // Store broadcast URL if needed for WebRTC signaling
            }
        }
        
        // Read config from shared App Group
        if let sharedDefaults = UserDefaults(suiteName: "group.com.ghost.ghost_sovereign"),
           let captureConfig = sharedDefaults.dictionary(forKey: "screenCaptureConfig") {
            NSLog("GhostScreenCaptureExtension: Capture config: \(captureConfig)")
        }
        
        isSetupComplete = true
        
        // Notify the main app that broadcast started
        DispatchQueue.main.async {
            let center = CFNotificationCenterGetDarwinNotifyCenter()
            let notificationName = "com.ghost.ghost_sovereign.screen_capture.started" as CFString
            CFNotificationCenterPostNotification(center, CFNotificationName(notificationName), nil, nil, true)
        }
    }
    
    override func broadcastPaused() {
        NSLog("GhostScreenCaptureExtension: Broadcast paused")
    }
    
    override func broadcastResumed() {
        NSLog("GhostScreenCaptureExtension: Broadcast resumed")
    }
    
    override func broadcastFinished() {
        NSLog("GhostScreenCaptureExtension: Broadcast finished")
        
        isSetupComplete = false
        
        // Notify the main app that broadcast finished
        DispatchQueue.main.async {
            let center = CFNotificationCenterGetDarwinNotifyCenter()
            let notificationName = "com.ghost.ghost_sovereign.screen_capture.finished" as CFString
            CFNotificationCenterPostNotification(center, CFNotificationName(notificationName), nil, nil, true)
        }
    }
    
    override func processSampleBuffer(_ sampleBuffer: CMSampleBuffer, with sampleBufferType: RPSampleBufferType) {
        guard isSetupComplete else { return }
        
        switch sampleBufferType {
        case .video:
            processVideoSampleBuffer(sampleBuffer)
        case .audioApp:
            processAudioSampleBuffer(sampleBuffer, isAppAudio: true)
        case .audioMic:
            processAudioSampleBuffer(sampleBuffer, isAppAudio: false)
        @unknown default:
            break
        }
    }
    
    private func processVideoSampleBuffer(_ sampleBuffer: CMSampleBuffer) {
        frameCount += 1
        
        // Forward video frames to main app via Darwin notification
        // The main app's iOSScreenCaptureHandler will receive these
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let presentationTime = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        let timeStampNs = CMTimeGetSeconds(presentationTime) * 1_000_000_000
        
        // Post notification with frame info (main app will access pixel buffer via shared memory)
        frameQueue.async { [weak self] in
            guard let self = self else { return }
            
            var userInfo: [String: Any] = [
                "frameCount": self.frameCount,
                "timestamp": timeStampNs,
                "width": CVPixelBufferGetWidth(pixelBuffer),
                "height": CVPixelBufferGetHeight(pixelBuffer)
            ]
            
            // Note: We can't pass the pixel buffer directly through Darwin notification
            // The main app will need to access it via a shared IOSurface or similar mechanism
            // For now, we just signal that a frame is available
            
            let center = CFNotificationCenterGetDarwinNotifyCenter()
            let notificationName = "com.ghost.ghost_sovereign.screen_capture.frame" as CFString
            CFNotificationCenterPostNotification(center, CFNotificationName(notificationName), nil, userInfo as CFDictionary, true)
        }
    }
    
    private func processAudioSampleBuffer(_ sampleBuffer: CMSampleBuffer, isAppAudio: Bool) {
        // Forward audio samples if needed
        // Similar approach to video but with audio format handling
        let presentationTime = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        let timeStampNs = CMTimeGetSeconds(presentationTime) * 1_000_000_000
        
        var userInfo: [String: Any] = [
            "isAppAudio": isAppAudio,
            "timestamp": timeStampNs,
            "dataByteSize": CMSampleBufferGetTotalSampleSize(sampleBuffer)
        ]
        
        let center = CFNotificationCenterGetDarwinNotifyCenter()
        let notificationName = "com.ghost.ghost_sovereign.screen_capture.audio" as CFString
        CFNotificationCenterPostNotification(center, CFNotificationName(notificationName), nil, userInfo as CFDictionary, true)
    }
}