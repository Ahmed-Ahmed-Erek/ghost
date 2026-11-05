//
//  AppDelegate.swift
//  GhostSovereign
//
//  Main application delegate for Ghost Sovereign iOS app.
//

import UIKit
import Flutter
import AVFoundation
import UserNotifications

@UIApplicationMain
@objc class AppDelegate: FlutterAppDelegate {
    
    override func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
    ) -> Bool {
        // Register Flutter plugins
        GeneratedPluginRegistrant.register(with: self)
        
        // Register screen capture plugin
        iOSScreenCapturePlugin.register(with: registrar(forPlugin: "iOSScreenCapturePlugin")!)
        
        // Configure audio session for VoIP
        configureAudioSession()
        
        registerForRemoteNotifications(application)
        
        return super.application(application, didFinishLaunchingWithOptions: launchOptions)
    }
    
    override func application(
        _ application: UIApplication,
        didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data
    ) {
        super.application(application, didRegisterForRemoteNotificationsWithDeviceToken: deviceToken)
    }
    
    override func application(
        _ application: UIApplication,
        didFailToRegisterForRemoteNotificationsWithError error: Error
    ) {
        NSLog("GhostSovereign: Remote notification registration failed: \(error.localizedDescription)")
        super.application(application, didFailToRegisterForRemoteNotificationsWithError: error)
    }
    
    override func application(
        _ application: UIApplication,
        didReceiveRemoteNotification userInfo: [AnyHashable: Any],
        fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void
    ) {
        super.application(
            application,
            didReceiveRemoteNotification: userInfo,
            fetchCompletionHandler: completionHandler
        )
    }
    
    override func applicationDidBecomeActive(_ application: UIApplication) {
        super.applicationDidBecomeActive(application)
        // Reconnect P2P when app becomes active
        if let controller = window?.rootViewController as? FlutterViewController {
            let channel = FlutterMethodChannel(name: "ghost_sovereign/lifecycle", binaryMessenger: controller.binaryMessenger)
            channel.invokeMethod("appDidBecomeActive", arguments: nil)
        }
    }
    
    override func applicationWillResignActive(_ application: UIApplication) {
        super.applicationWillResignActive(application)
        // Notify Flutter of background transition
        if let controller = window?.rootViewController as? FlutterViewController {
            let channel = FlutterMethodChannel(name: "ghost_sovereign/lifecycle", binaryMessenger: controller.binaryMessenger)
            channel.invokeMethod("appWillResignActive", arguments: nil)
        }
    }
    
    override func applicationDidEnterBackground(_ application: UIApplication) {
        super.applicationDidEnterBackground(application)
        if let controller = window?.rootViewController as? FlutterViewController {
            let channel = FlutterMethodChannel(name: "ghost_sovereign/lifecycle", binaryMessenger: controller.binaryMessenger)
            channel.invokeMethod("appDidEnterBackground", arguments: nil)
        }
    }
    
    override func applicationWillEnterForeground(_ application: UIApplication) {
        super.applicationWillEnterForeground(application)
        if let controller = window?.rootViewController as? FlutterViewController {
            let channel = FlutterMethodChannel(name: "ghost_sovereign/lifecycle", binaryMessenger: controller.binaryMessenger)
            channel.invokeMethod("appWillEnterForeground", arguments: nil)
        }
    }
    
    override func applicationWillTerminate(_ application: UIApplication) {
        super.applicationWillTerminate(application)
        if let controller = window?.rootViewController as? FlutterViewController {
            let channel = FlutterMethodChannel(name: "ghost_sovereign/lifecycle", binaryMessenger: controller.binaryMessenger)
            channel.invokeMethod("appWillTerminate", arguments: nil)
        }
    }
    
    // MARK: - Private Methods
    
    private func configureAudioSession() {
        let audioSession = AVAudioSession.sharedInstance()
        do {
            try audioSession.setCategory(.playAndRecord, mode: .voiceChat, options: [.allowBluetooth, .allowBluetoothA2DP, .duckOthers])
            try audioSession.setActive(true)
            NSLog("GhostSovereign: Audio session configured for VoIP")
        } catch {
            NSLog("GhostSovereign: Failed to configure audio session: \(error)")
        }
    }
    
    private func registerForRemoteNotifications(_ application: UIApplication) {
        application.registerForRemoteNotifications()
    }
}