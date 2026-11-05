// ignore: unused_import
import 'package:intl/intl.dart' as intl;
import 'app_localizations.dart';

// ignore_for_file: type=lint

/// The translations for English (`en`).
class AppLocalizationsEn extends AppLocalizations {
  AppLocalizationsEn([String locale = 'en']) : super(locale);

  @override
  String get callIncoming => 'Incoming call';

  @override
  String get callOutgoing => 'Calling';

  @override
  String get callRinging => 'Ringing';

  @override
  String get callConnected => 'Connected';

  @override
  String get callEnded => 'Call ended';

  @override
  String get callFailed => 'Call failed';

  @override
  String get voiceCall => 'Voice call';

  @override
  String get videoCall => 'Video call';

  @override
  String get muteMicrophone => 'Mute microphone';

  @override
  String get unmuteMicrophone => 'Unmute microphone';

  @override
  String get turnCameraOff => 'Turn camera off';

  @override
  String get turnCameraOn => 'Turn camera on';

  @override
  String get switchCamera => 'Switch camera';

  @override
  String get speakerphone => 'Toggle speakerphone';

  @override
  String get shareScreen => 'Share screen';

  @override
  String get stopScreenShare => 'Stop screen sharing';

  @override
  String get endCall => 'End call';

  @override
  String get acceptCall => 'Accept call';

  @override
  String get rejectCall => 'Reject call';

  @override
  String get searchConversation => 'Search in conversation';

  @override
  String get closeSearch => 'Close search';

  @override
  String get disappearingTimer => 'Disappearing timer';

  @override
  String get createPoll => 'Create poll';

  @override
  String get scheduleMessage => 'Schedule message';

  @override
  String get openBots => 'Open bots';

  @override
  String get openPayments => 'Open payments';

  @override
  String get shareContact => 'Share contact';

  @override
  String get shareLocation => 'Share location';

  @override
  String get shareLiveLocation => 'Share live location';

  @override
  String get stopSharingLocation => 'Stop sharing location';

  @override
  String get stickerGif => 'Stickers and GIFs';

  @override
  String get attachFile => 'Attach file';

  @override
  String get chooseImage => 'Choose image';

  @override
  String get sendMessage => 'Send message';

  @override
  String get recordVoiceMessage => 'Record voice message';

  @override
  String get stopRecording => 'Stop recording';

  @override
  String get noMessages => 'No messages yet';

  @override
  String get noSearchResults => 'No results';

  @override
  String get messageHint => 'Message';

  @override
  String get liveLocationTitle => 'Live location';

  @override
  String get liveLocationConsent => 'Share your live location for 15 minutes?';

  @override
  String get liveLocationPermissionDenied =>
      'Location permission is required to share live location.';

  @override
  String get liveLocationExpired => 'Live location expired';

  @override
  String get cancel => 'Cancel';

  @override
  String peerSharingScreen(String peerName) {
    return '$peerName is sharing screen';
  }

  @override
  String get reply => 'Reply';

  @override
  String get react => 'React';

  @override
  String get forward => 'Forward';

  @override
  String get edit => 'Edit';

  @override
  String get save => 'Save';

  @override
  String get deleteForEveryone => 'Delete for everyone';

  @override
  String get deleteForMe => 'Delete for me';

  @override
  String get copyText => 'Copy text';

  @override
  String get saved => 'Saved';

  @override
  String saveFailed(String error) {
    return 'Save failed: $error';
  }

  @override
  String get nothingToCopy => 'Nothing to copy';

  @override
  String get copied => 'Copied';

  @override
  String get editMessage => 'Edit message';

  @override
  String get shareContactTitle => 'Share contact';

  @override
  String get question => 'Question';

  @override
  String get option => 'Option';

  @override
  String get create => 'Create';

  @override
  String get scheduleForTenMinutes => 'Schedule for +10m';

  @override
  String pollCreated(String id) {
    return 'Poll created: $id';
  }

  @override
  String get pollFailed => 'Poll failed';

  @override
  String get scheduled => 'Scheduled';

  @override
  String get scheduleFailed => 'Schedule failed';

  @override
  String get searchInConversation => 'Search in conversation...';

  @override
  String get userBlocked => 'User blocked';

  @override
  String blockFailed(String error) {
    return 'Block failed: $error';
  }

  @override
  String get blockUser => 'Block user';

  @override
  String get markAsRead => 'Mark as read';

  @override
  String get sweepExpired => 'Sweep expired';

  @override
  String get peerTyping => 'Peer is typing…';

  @override
  String get peersTyping => 'Peers are typing…';

  @override
  String disappearingSeconds(String seconds) {
    return 'Disappearing: $seconds s';
  }

  @override
  String replyingTo(String message) {
    return 'Replying to $message';
  }

  @override
  String locationFailed(String error) {
    return 'Location failed: $error';
  }

  @override
  String get fileTooLarge => 'File too large (max 200MB for P2P media)';

  @override
  String errorWithDetails(String error) {
    return 'Error: $error';
  }

  @override
  String micError(String error) {
    return 'Microphone error: $error';
  }

  @override
  String recordingError(String error) {
    return 'Recording error: $error';
  }

  @override
  String reactionFailed(String error) {
    return 'Reaction failed: $error';
  }

  @override
  String forwardedTo(String name) {
    return 'Forwarded to $name';
  }

  @override
  String groupCallFailed(String error) {
    return 'Group call failed: $error';
  }

  @override
  String callFailedDetails(String error) {
    return 'Call failed: $error';
  }

  @override
  String get presence => 'Presence';

  @override
  String get messageInput => 'Message input';

  @override
  String get typeMessage => 'Type a message';

  @override
  String get contact => 'Contact';

  @override
  String get peer => 'Peer';

  @override
  String get online => 'Online';

  @override
  String get offline => 'Offline';

  @override
  String get timerOff => 'Off';

  @override
  String get timer15Seconds => '15s';

  @override
  String get timer1Minute => '1m';

  @override
  String get timer5Minutes => '5m';

  @override
  String get timer1Hour => '1h';

  @override
  String get timer1Day => '1d';

  @override
  String messageReference(String id) {
    return 'message $id';
  }

  @override
  String get errorPinTooShort => 'Choose a PIN with at least 6 digits.';

  @override
  String get errorMlKemMissing =>
      'Secure hybrid keys are unavailable. Update the app or try again later.';

  @override
  String get errorNetworkUnavailable =>
      'Could not reach the secure network. Check your connection and try again.';

  @override
  String get errorPrekeyBundleRegenerateRequired =>
      'Your secure session keys need refreshing. Reopen the app and try again.';

  @override
  String get errorUsernameUnavailable =>
      'That username is already taken. Choose another one.';

  @override
  String get errorUsernameNotFound =>
      'We couldn’t find that username. Check it and try again.';

  @override
  String get errorPairingExpired =>
      'This device link expired. Generate a fresh QR code and try again.';

  @override
  String get errorPairingFailed =>
      'Could not complete device pairing. Try again with a fresh QR code.';

  @override
  String get errorInvalidContactQr =>
      'That QR code does not contain a valid Ghost contact.';

  @override
  String get errorNameRequired => 'Enter a name to continue.';

  @override
  String get errorCameraUnavailable =>
      'Camera access is unavailable. Check camera permissions.';

  @override
  String get errorQrUnavailable => 'Your QR code is not available yet.';

  @override
  String get errorGeneric => 'Something went wrong. Please try again.';

  @override
  String get onboardingIdentityTitle => 'Create your identity';

  @override
  String get onboardingSecurityTitle => 'Security check';

  @override
  String get onboardingReadyTitle => 'You’re ready';

  @override
  String get contactAddTitle => 'Add contact';

  @override
  String get contactUsernameTab => 'Username';

  @override
  String get contactQrTab => 'QR code';

  @override
  String get contactPasteLinkTab => 'Paste link';

  @override
  String get devicesTitle => 'Your devices';

  @override
  String get devicesPairingWaiting => 'Waiting for the new device to scan…';

  @override
  String get devicesPairingApproved => 'Device approved and linked.';

  @override
  String get devicesPairingFailed =>
      'Pairing expired or failed. Generate a new QR code.';

  @override
  String devicesPairingExpires(String minutes, String seconds) {
    return 'QR expires in $minutes:$seconds';
  }
}
