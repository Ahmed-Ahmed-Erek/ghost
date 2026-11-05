//
//  iOSScreenCapturePlugin.swift
//  GhostSovereign
//
//  Flutter plugin for iOS screen capture using ReplayKit Broadcast Extension.
//

import Foundation
import Flutter
import ReplayKit

@objc public class iOSScreenCapturePlugin: NSObject, FlutterPlugin {
    
    public static func register(with registrar: FlutterPluginRegistrar) {
        let channel = FlutterMethodChannel(name: "ghost_sovereign/screen_capture", binaryMessenger: registrar.messenger())
        let eventChannel = FlutterEventChannel(name: "ghost_sovereign/screen_capture_events", binaryMessenger: registrar.messenger())
        
        let instance = iOSScreenCapturePlugin()
        eventChannel.setStreamHandler(instance)
        channel.setMethodCallHandler(instance.handle)
    }
    
    private var eventSink: FlutterEventSink?
    private var broadcastController: RPBroadcastController?
    private var broadcastActivityController: RPBroadcastActivityViewController?
    private var resultCallback: FlutterResult?
    private var isCapturing = false
    
    private override init() {
        super.init()
        broadcastController = RPBroadcastController.shared()
    }
    
    public func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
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
            
            startCapture(result: result)
            
        case "stopCapture":
            stopCapture()
            result(true)
            
        case "isCapturing":
            result(isCapturing)
            
        default:
            result(FlutterMethodNotImplemented)
        }
    }
    
    private func startCapture(result: @escaping FlutterResult) {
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
            DispatchQueue.main.async {
                if let rootVC = UIApplication.shared.keyWindow?.rootViewController {
                    rootVC.present(broadcastActivityController!, animated: true)
                } else {
                    self.resultCallback?(FlutterError(code: "NO_ROOT_VC", message: "No root view controller", details: nil))
                }
            }
        }
    }
    
    private func stopCapture() {
        guard isCapturing else { return }
        
        broadcastController?.finishBroadcast { [weak self] error in
            if let error = error {
                NSLog("iOSScreenCapture: Failed to stop broadcast: \(error)")
            }
            self?.isCapturing = false
            self?.eventSink?(["event": "stopped"])
        }
    }
    
    // MARK: - FlutterStreamHandler
    
    public func onListen(withArguments arguments: Any?, eventSink events: @escaping FlutterEventSink) -> FlutterError? {
        self.eventSink = events
        return nil
    }
    
    public func onCancel(withArguments arguments: Any?) -> FlutterError? {
        self.eventSink = nil
        return nil
    }
}

// MARK: - RPBroadcastActivityViewControllerDelegate

extension iOSScreenCapturePlugin: RPBroadcastActivityViewControllerDelegate {
    
    public func broadcastActivityViewController(
        _ broadcastActivityViewController: RPBroadcastActivityViewController,
        didFinishWith broadcastController: RPBroadcastController?,
        error: Error?
    ) {
        broadcastActivityViewController.dismiss(animated: true) { [weak self] in
            if let error = error {
                NSLog("iOSScreenCapture: Broadcast picker error: \(error)")
                self?.resultCallback?(FlutterError(code: "PICKER_ERROR", message: error.localizedDescription, details: nil))
                return
            }
            
            // User selected our broadcast extension
            if let controller = broadcastController {
                self?.broadcastController = controller
                
                // Start the broadcast with our extension
                controller.startBroadcast { [weak self] error in
                    if let error = error {
                        NSLog("iOSScreenCapture: Failed to start broadcast: \(error)")
                        self?.resultCallback?(FlutterError(code: "START_FAILED", message: error.localizedDescription, details: nil))
                    } else {
                        NSLog("iOSScreenCapture: Broadcast started successfully")
                        self?.isCapturing = true
                        self?.eventSink?(["event": "started"])
                        self?.resultCallback?(true)
                    }
                }
            }
        }
    }
}