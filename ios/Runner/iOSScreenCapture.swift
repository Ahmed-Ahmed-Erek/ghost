//
//  iOSScreenCapture.swift
//  GhostSovereign
//
//  iOS Screen Capture integration using ReplayKit Broadcast Upload Extension.
//  This provides screen sharing capability for iOS by launching the system
//  broadcast picker and receiving frames via the Broadcast Extension.
//

import Foundation
import ReplayKit
import WebRTC
import Flutter

@objc public class iOSScreenCapture: NSObject {
    
    public static let shared = iOSScreenCapture()
    
    private var broadcastController: RPBroadcastController?
    private var broadcastActivityController: RPBroadcastActivityViewController?
    private var videoCapturer: RTCVideoCapturer?
    private var localVideoTrack: RTCVideoTrack?
    private var peerConnection: RTCPeerConnection?
    private var isCapturing = false
    private var resultCallback: FlutterResult?
    private var eventSink: FlutterEventSink?
    
    private override init() {
        super.init()
        setupBroadcastController()
        setupNotificationObservers()
    }
    
    private func setupBroadcastController() {
        broadcastController = RPBroadcastController.shared()
    }
    
    private func setupNotificationObservers() {
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(broadcastStarted),
            name: Notification.Name("GhostScreenCaptureBroadcastStarted"),
            object: nil
        )
        
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(broadcastFinished),
            name: Notification.Name("GhostScreenCaptureBroadcastFinished"),
            object: nil
        )
    }
    
    @objc private func broadcastStarted(notification: Notification) {
        NSLog("iOSScreenCapture: Broadcast started via extension")
        isCapturing = true
        
        // Initialize WebRTC video capturer to receive frames from extension
        setupVideoCapturer()
        
        eventSink?(["event": "started"])
    }
    
    @objc private func broadcastFinished(notification: Notification) {
        NSLog("iOSScreenCapture: Broadcast finished")
        isCapturing = false
        cleanup()
        
        eventSink?(["event": "stopped"])
    }
    
    private func setupVideoCapturer() {
        // Create custom video capturer that receives frames from broadcast extension
        videoCapturer = RTCVideoCapturer(delegate: iOSVideoCapturerDelegate(capture: self))
    }
    
    // MARK: - Public API
    
    /// Start screen capture by presenting the system broadcast picker
    public func startCapture(result: @escaping FlutterResult) {
        guard !isCapturing else {
            result(true)
            return
        }
        
        self.resultCallback = result
        
        // Check if broadcast extension is available
        guard RPBroadcastController.shared().isBroadcasting == false else {
            result(FlutterError(code: "ALREADY_BROADCASTING", message: "Already broadcasting", details: nil))
            return
        }
        
        // Present the system broadcast picker UI
        // This shows a system dialog letting user choose "Ghost Sovereign" broadcast extension
        RPBroadcastActivityViewController.load { [weak self] (broadcastActivityController, error) in
            guard let self = self else { return }
            
            if let error = error {
                NSLog("iOSScreenCapture: Failed to load broadcast picker: \(error)")
                self.resultCallback?(FlutterError(code: "LOAD_FAILED", message: error.localizedDescription, details: nil))
                return
            }
            
            self.broadcastActivityController = broadcastActivityController
            broadcastActivityController?.delegate = self
            
            // Present the picker
            if let rootVC = UIApplication.shared.keyWindow?.rootViewController {
                rootVC.present(broadcastActivityController!, animated: true) {
                    // Picker presented successfully
                }
            } else {
                self.resultCallback?(FlutterError(code: "NO_ROOT_VC", message: "No root view controller", details: nil))
            }
        }
    }
    
    public func stopCapture() {
        guard isCapturing else { return }
        
        // Stop the broadcast
        broadcastController?.finishBroadcast { [weak self] error in
            if let error = error {
                NSLog("iOSScreenCapture: Failed to stop broadcast: \(error)")
            }
            self?.isCapturing = false
            self?.cleanup()
        }
    }
    
    public func isCaptureActive() -> Bool {
        return isCapturing
    }
    
    public func createLocalVideoTrack() -> RTCVideoTrack? {
        guard let videoCapturer = videoCapturer else { return nil }
        let videoSource = RTCPeerConnectionFactory.shared().videoSource(with: videoCapturer)
        localVideoTrack = RTCPeerConnectionFactory.shared().videoTrack(with: videoSource, trackId: "screenTrack")
        return localVideoTrack
    }
    
    public func setPeerConnection(_ pc: RTCPeerConnection) {
        self.peerConnection = pc
    }
    
    public func setEventSink(_ sink: @escaping FlutterEventSink) {
        self.eventSink = sink
    }
    
    private func cleanup() {
        videoCapturer = nil
        localVideoTrack = nil
        peerConnection = nil
    }
    
    deinit {
        NotificationCenter.default.removeObserver(self)
    }
}

// MARK: - RPBroadcastActivityViewControllerDelegate

extension iOSScreenCapture: RPBroadcastActivityViewControllerDelegate {
    
    public func broadcastActivityViewController(
        _ broadcastActivityViewController: RPBroadcastActivityViewController,
        didFinishWith broadcastController: RPBroadcastController?,
        error: Error?
    ) {
        broadcastActivityViewController.dismiss(animated: true) {
            if let error = error {
                NSLog("iOSScreenCapture: Broadcast picker error: \(error)")
                self.resultCallback?(FlutterError(code: "PICKER_ERROR", message: error.localizedDescription, details: nil))
                return
            }
            
            // User selected our broadcast extension
            if let controller = broadcastController {
                self.broadcastController = controller
                
                // Start the broadcast with our extension
                controller.startBroadcast { [weak self] error in
                    if let error = error {
                        NSLog("iOSScreenCapture: Failed to start broadcast: \(error)")
                        self?.resultCallback?(FlutterError(code: "START_FAILED", message: error.localizedDescription, details: nil))
                    } else {
                        NSLog("iOSScreenCapture: Broadcast started successfully")
                        self?.resultCallback?(true)
                    }
                }
            }
        }
    }
}

// MARK: - Video Capturer Delegate

class iOSVideoCapturerDelegate: NSObject, RTCVideoCapturerDelegate {
    weak var capture: iOSScreenCapture?
    
    init(capture: iOSScreenCapture) {
        self.capture = capture
    }
    
    func capturer(_ capturer: RTCVideoCapturer, didCapture frame: RTCVideoFrame) {
        // Frame delivered to WebRTC pipeline
    }
    
    func capturer(_ capturer: RTCVideoCapturer, didChangeCaptureSize width: Int32, height: Int32) {
        NSLog("iOSScreenCapture: Capture size changed to \(width)x\(height)")
    }
}

// MARK: - Flutter Plugin Registration

@objc public class iOSScreenCapturePlugin: NSObject, FlutterPlugin {
    
    public static func register(with registrar: FlutterPluginRegistrar) {
        let channel = FlutterMethodChannel(name: "ghost_sovereign/screen_capture", binaryMessenger: registrar.messenger())
        let eventChannel = FlutterEventChannel(name: "ghost_sovereign/screen_capture_events", binaryMessenger: registrar.messenger())
        
        let instance = iOSScreenCapture.shared
        eventChannel.setStreamHandler(instance)
        
        let handler = iOSScreenCaptureMethodHandler(capture: instance)
        channel.setMethodCallHandler(handler)
    }
}

class iOSScreenCaptureMethodHandler: NSObject, FlutterMethodCallHandler {
    let capture: iOSScreenCapture
    
    init(capture: iOSScreenCapture) {
        self.capture = capture
    }
    
    func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        switch call.method {
        case "startCapture":
            let args = call.arguments as? [String: Any] ?? [:]
            let width = args["width"] as? Int ?? 1920
            let height = args["height"] as? Int ?? 1080
            let frameRate = args["frameRate"] as? Int ?? 30
            let includeAudio = args["includeAudio"] as? Bool ?? true
            
            // Store config for the broadcast extension
            UserDefaults(suiteName: "group.com.ghost.ghost_sovereign")?.set([
                "width": width,
                "height": height,
                "frameRate": frameRate,
                "includeAudio": includeAudio
            ], forKey: "screenCaptureConfig")
            
            capture.startCapture(result: result)
            
        case "stopCapture":
            capture.stopCapture()
            result(true)
            
        case "isCapturing":
            result(capture.isCaptureActive())
            
        default:
            result(FlutterMethodNotImplemented)
        }
    }
}

extension iOSScreenCapture: FlutterStreamHandler {
    public func onListen(withArguments arguments: Any?, eventSink events: @escaping FlutterEventSink) -> FlutterError? {
        self.eventSink = events
        return nil
    }
    
    public func onCancel(withArguments arguments: Any?) -> FlutterError? {
        self.eventSink = nil
        return nil
    }
}