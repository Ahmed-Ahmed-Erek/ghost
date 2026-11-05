import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:intl/intl.dart' as intl;

import 'app_localizations_ar.dart';
import 'app_localizations_en.dart';
import 'app_localizations_es.dart';
import 'app_localizations_fr.dart';

// ignore_for_file: type=lint

/// Callers can lookup localized strings with an instance of AppLocalizations
/// returned by `AppLocalizations.of(context)`.
///
/// Applications need to include `AppLocalizations.delegate()` in their app's
/// `localizationDelegates` list, and the locales they support in the app's
/// `supportedLocales` list. For example:
///
/// ```dart
/// import 'l10n/app_localizations.dart';
///
/// return MaterialApp(
///   localizationsDelegates: AppLocalizations.localizationsDelegates,
///   supportedLocales: AppLocalizations.supportedLocales,
///   home: MyApplicationHome(),
/// );
/// ```
///
/// ## Update pubspec.yaml
///
/// Please make sure to update your pubspec.yaml to include the following
/// packages:
///
/// ```yaml
/// dependencies:
///   # Internationalization support.
///   flutter_localizations:
///     sdk: flutter
///   intl: any # Use the pinned version from flutter_localizations
///
///   # Rest of dependencies
/// ```
///
/// ## iOS Applications
///
/// iOS applications define key application metadata, including supported
/// locales, in an Info.plist file that is built into the application bundle.
/// To configure the locales supported by your app, you’ll need to edit this
/// file.
///
/// First, open your project’s ios/Runner.xcworkspace Xcode workspace file.
/// Then, in the Project Navigator, open the Info.plist file under the Runner
/// project’s Runner folder.
///
/// Next, select the Information Property List item, select Add Item from the
/// Editor menu, then select Localizations from the pop-up menu.
///
/// Select and expand the newly-created Localizations item then, for each
/// locale your application supports, add a new item and select the locale
/// you wish to add from the pop-up menu in the Value field. This list should
/// be consistent with the languages listed in the AppLocalizations.supportedLocales
/// property.
abstract class AppLocalizations {
  AppLocalizations(String locale)
    : localeName = intl.Intl.canonicalizedLocale(locale.toString());

  final String localeName;

  static AppLocalizations? of(BuildContext context) {
    return Localizations.of<AppLocalizations>(context, AppLocalizations);
  }

  static const LocalizationsDelegate<AppLocalizations> delegate =
      _AppLocalizationsDelegate();

  /// A list of this localizations delegate along with the default localizations
  /// delegates.
  ///
  /// Returns a list of localizations delegates containing this delegate along with
  /// GlobalMaterialLocalizations.delegate, GlobalCupertinoLocalizations.delegate,
  /// and GlobalWidgetsLocalizations.delegate.
  ///
  /// Additional delegates can be added by appending to this list in
  /// MaterialApp. This list does not have to be used at all if a custom list
  /// of delegates is preferred or required.
  static const List<LocalizationsDelegate<dynamic>> localizationsDelegates =
      <LocalizationsDelegate<dynamic>>[
        delegate,
        GlobalMaterialLocalizations.delegate,
        GlobalCupertinoLocalizations.delegate,
        GlobalWidgetsLocalizations.delegate,
      ];

  /// A list of this localizations delegate's supported locales.
  static const List<Locale> supportedLocales = <Locale>[
    Locale('ar'),
    Locale('en'),
    Locale('es'),
    Locale('fr'),
  ];

  /// No description provided for @callIncoming.
  ///
  /// In en, this message translates to:
  /// **'Incoming call'**
  String get callIncoming;

  /// No description provided for @callOutgoing.
  ///
  /// In en, this message translates to:
  /// **'Calling'**
  String get callOutgoing;

  /// No description provided for @callRinging.
  ///
  /// In en, this message translates to:
  /// **'Ringing'**
  String get callRinging;

  /// No description provided for @callConnected.
  ///
  /// In en, this message translates to:
  /// **'Connected'**
  String get callConnected;

  /// No description provided for @callEnded.
  ///
  /// In en, this message translates to:
  /// **'Call ended'**
  String get callEnded;

  /// No description provided for @callFailed.
  ///
  /// In en, this message translates to:
  /// **'Call failed'**
  String get callFailed;

  /// No description provided for @voiceCall.
  ///
  /// In en, this message translates to:
  /// **'Voice call'**
  String get voiceCall;

  /// No description provided for @videoCall.
  ///
  /// In en, this message translates to:
  /// **'Video call'**
  String get videoCall;

  /// No description provided for @muteMicrophone.
  ///
  /// In en, this message translates to:
  /// **'Mute microphone'**
  String get muteMicrophone;

  /// No description provided for @unmuteMicrophone.
  ///
  /// In en, this message translates to:
  /// **'Unmute microphone'**
  String get unmuteMicrophone;

  /// No description provided for @turnCameraOff.
  ///
  /// In en, this message translates to:
  /// **'Turn camera off'**
  String get turnCameraOff;

  /// No description provided for @turnCameraOn.
  ///
  /// In en, this message translates to:
  /// **'Turn camera on'**
  String get turnCameraOn;

  /// No description provided for @switchCamera.
  ///
  /// In en, this message translates to:
  /// **'Switch camera'**
  String get switchCamera;

  /// No description provided for @speakerphone.
  ///
  /// In en, this message translates to:
  /// **'Toggle speakerphone'**
  String get speakerphone;

  /// No description provided for @shareScreen.
  ///
  /// In en, this message translates to:
  /// **'Share screen'**
  String get shareScreen;

  /// No description provided for @stopScreenShare.
  ///
  /// In en, this message translates to:
  /// **'Stop screen sharing'**
  String get stopScreenShare;

  /// No description provided for @endCall.
  ///
  /// In en, this message translates to:
  /// **'End call'**
  String get endCall;

  /// No description provided for @acceptCall.
  ///
  /// In en, this message translates to:
  /// **'Accept call'**
  String get acceptCall;

  /// No description provided for @rejectCall.
  ///
  /// In en, this message translates to:
  /// **'Reject call'**
  String get rejectCall;

  /// No description provided for @searchConversation.
  ///
  /// In en, this message translates to:
  /// **'Search in conversation'**
  String get searchConversation;

  /// No description provided for @closeSearch.
  ///
  /// In en, this message translates to:
  /// **'Close search'**
  String get closeSearch;

  /// No description provided for @disappearingTimer.
  ///
  /// In en, this message translates to:
  /// **'Disappearing timer'**
  String get disappearingTimer;

  /// No description provided for @createPoll.
  ///
  /// In en, this message translates to:
  /// **'Create poll'**
  String get createPoll;

  /// No description provided for @scheduleMessage.
  ///
  /// In en, this message translates to:
  /// **'Schedule message'**
  String get scheduleMessage;

  /// No description provided for @openBots.
  ///
  /// In en, this message translates to:
  /// **'Open bots'**
  String get openBots;

  /// No description provided for @openPayments.
  ///
  /// In en, this message translates to:
  /// **'Open payments'**
  String get openPayments;

  /// No description provided for @shareContact.
  ///
  /// In en, this message translates to:
  /// **'Share contact'**
  String get shareContact;

  /// No description provided for @shareLocation.
  ///
  /// In en, this message translates to:
  /// **'Share location'**
  String get shareLocation;

  /// No description provided for @shareLiveLocation.
  ///
  /// In en, this message translates to:
  /// **'Share live location'**
  String get shareLiveLocation;

  /// No description provided for @stopSharingLocation.
  ///
  /// In en, this message translates to:
  /// **'Stop sharing location'**
  String get stopSharingLocation;

  /// No description provided for @stickerGif.
  ///
  /// In en, this message translates to:
  /// **'Stickers and GIFs'**
  String get stickerGif;

  /// No description provided for @attachFile.
  ///
  /// In en, this message translates to:
  /// **'Attach file'**
  String get attachFile;

  /// No description provided for @chooseImage.
  ///
  /// In en, this message translates to:
  /// **'Choose image'**
  String get chooseImage;

  /// No description provided for @sendMessage.
  ///
  /// In en, this message translates to:
  /// **'Send message'**
  String get sendMessage;

  /// No description provided for @recordVoiceMessage.
  ///
  /// In en, this message translates to:
  /// **'Record voice message'**
  String get recordVoiceMessage;

  /// No description provided for @stopRecording.
  ///
  /// In en, this message translates to:
  /// **'Stop recording'**
  String get stopRecording;

  /// No description provided for @noMessages.
  ///
  /// In en, this message translates to:
  /// **'No messages yet'**
  String get noMessages;

  /// No description provided for @noSearchResults.
  ///
  /// In en, this message translates to:
  /// **'No results'**
  String get noSearchResults;

  /// No description provided for @messageHint.
  ///
  /// In en, this message translates to:
  /// **'Message'**
  String get messageHint;

  /// No description provided for @liveLocationTitle.
  ///
  /// In en, this message translates to:
  /// **'Live location'**
  String get liveLocationTitle;

  /// No description provided for @liveLocationConsent.
  ///
  /// In en, this message translates to:
  /// **'Share your live location for 15 minutes?'**
  String get liveLocationConsent;

  /// No description provided for @liveLocationPermissionDenied.
  ///
  /// In en, this message translates to:
  /// **'Location permission is required to share live location.'**
  String get liveLocationPermissionDenied;

  /// No description provided for @liveLocationExpired.
  ///
  /// In en, this message translates to:
  /// **'Live location expired'**
  String get liveLocationExpired;

  /// No description provided for @cancel.
  ///
  /// In en, this message translates to:
  /// **'Cancel'**
  String get cancel;

  /// No description provided for @peerSharingScreen.
  ///
  /// In en, this message translates to:
  /// **'{peerName} is sharing screen'**
  String peerSharingScreen(String peerName);

  /// No description provided for @reply.
  ///
  /// In en, this message translates to:
  /// **'Reply'**
  String get reply;

  /// No description provided for @react.
  ///
  /// In en, this message translates to:
  /// **'React'**
  String get react;

  /// No description provided for @forward.
  ///
  /// In en, this message translates to:
  /// **'Forward'**
  String get forward;

  /// No description provided for @edit.
  ///
  /// In en, this message translates to:
  /// **'Edit'**
  String get edit;

  /// No description provided for @save.
  ///
  /// In en, this message translates to:
  /// **'Save'**
  String get save;

  /// No description provided for @deleteForEveryone.
  ///
  /// In en, this message translates to:
  /// **'Delete for everyone'**
  String get deleteForEveryone;

  /// No description provided for @deleteForMe.
  ///
  /// In en, this message translates to:
  /// **'Delete for me'**
  String get deleteForMe;

  /// No description provided for @copyText.
  ///
  /// In en, this message translates to:
  /// **'Copy text'**
  String get copyText;

  /// No description provided for @saved.
  ///
  /// In en, this message translates to:
  /// **'Saved'**
  String get saved;

  /// No description provided for @saveFailed.
  ///
  /// In en, this message translates to:
  /// **'Save failed: {error}'**
  String saveFailed(String error);

  /// No description provided for @nothingToCopy.
  ///
  /// In en, this message translates to:
  /// **'Nothing to copy'**
  String get nothingToCopy;

  /// No description provided for @copied.
  ///
  /// In en, this message translates to:
  /// **'Copied'**
  String get copied;

  /// No description provided for @editMessage.
  ///
  /// In en, this message translates to:
  /// **'Edit message'**
  String get editMessage;

  /// No description provided for @shareContactTitle.
  ///
  /// In en, this message translates to:
  /// **'Share contact'**
  String get shareContactTitle;

  /// No description provided for @question.
  ///
  /// In en, this message translates to:
  /// **'Question'**
  String get question;

  /// No description provided for @option.
  ///
  /// In en, this message translates to:
  /// **'Option'**
  String get option;

  /// No description provided for @create.
  ///
  /// In en, this message translates to:
  /// **'Create'**
  String get create;

  /// No description provided for @scheduleForTenMinutes.
  ///
  /// In en, this message translates to:
  /// **'Schedule for +10m'**
  String get scheduleForTenMinutes;

  /// No description provided for @pollCreated.
  ///
  /// In en, this message translates to:
  /// **'Poll created: {id}'**
  String pollCreated(String id);

  /// No description provided for @pollFailed.
  ///
  /// In en, this message translates to:
  /// **'Poll failed'**
  String get pollFailed;

  /// No description provided for @scheduled.
  ///
  /// In en, this message translates to:
  /// **'Scheduled'**
  String get scheduled;

  /// No description provided for @scheduleFailed.
  ///
  /// In en, this message translates to:
  /// **'Schedule failed'**
  String get scheduleFailed;

  /// No description provided for @searchInConversation.
  ///
  /// In en, this message translates to:
  /// **'Search in conversation...'**
  String get searchInConversation;

  /// No description provided for @userBlocked.
  ///
  /// In en, this message translates to:
  /// **'User blocked'**
  String get userBlocked;

  /// No description provided for @blockFailed.
  ///
  /// In en, this message translates to:
  /// **'Block failed: {error}'**
  String blockFailed(String error);

  /// No description provided for @blockUser.
  ///
  /// In en, this message translates to:
  /// **'Block user'**
  String get blockUser;

  /// No description provided for @markAsRead.
  ///
  /// In en, this message translates to:
  /// **'Mark as read'**
  String get markAsRead;

  /// No description provided for @sweepExpired.
  ///
  /// In en, this message translates to:
  /// **'Sweep expired'**
  String get sweepExpired;

  /// No description provided for @peerTyping.
  ///
  /// In en, this message translates to:
  /// **'Peer is typing…'**
  String get peerTyping;

  /// No description provided for @peersTyping.
  ///
  /// In en, this message translates to:
  /// **'Peers are typing…'**
  String get peersTyping;

  /// No description provided for @disappearingSeconds.
  ///
  /// In en, this message translates to:
  /// **'Disappearing: {seconds} s'**
  String disappearingSeconds(String seconds);

  /// No description provided for @replyingTo.
  ///
  /// In en, this message translates to:
  /// **'Replying to {message}'**
  String replyingTo(String message);

  /// No description provided for @locationFailed.
  ///
  /// In en, this message translates to:
  /// **'Location failed: {error}'**
  String locationFailed(String error);

  /// No description provided for @fileTooLarge.
  ///
  /// In en, this message translates to:
  /// **'File too large (max 200MB for P2P media)'**
  String get fileTooLarge;

  /// No description provided for @errorWithDetails.
  ///
  /// In en, this message translates to:
  /// **'Error: {error}'**
  String errorWithDetails(String error);

  /// No description provided for @micError.
  ///
  /// In en, this message translates to:
  /// **'Microphone error: {error}'**
  String micError(String error);

  /// No description provided for @recordingError.
  ///
  /// In en, this message translates to:
  /// **'Recording error: {error}'**
  String recordingError(String error);

  /// No description provided for @reactionFailed.
  ///
  /// In en, this message translates to:
  /// **'Reaction failed: {error}'**
  String reactionFailed(String error);

  /// No description provided for @forwardedTo.
  ///
  /// In en, this message translates to:
  /// **'Forwarded to {name}'**
  String forwardedTo(String name);

  /// No description provided for @groupCallFailed.
  ///
  /// In en, this message translates to:
  /// **'Group call failed: {error}'**
  String groupCallFailed(String error);

  /// No description provided for @callFailedDetails.
  ///
  /// In en, this message translates to:
  /// **'Call failed: {error}'**
  String callFailedDetails(String error);

  /// No description provided for @presence.
  ///
  /// In en, this message translates to:
  /// **'Presence'**
  String get presence;

  /// No description provided for @messageInput.
  ///
  /// In en, this message translates to:
  /// **'Message input'**
  String get messageInput;

  /// No description provided for @typeMessage.
  ///
  /// In en, this message translates to:
  /// **'Type a message'**
  String get typeMessage;

  /// No description provided for @contact.
  ///
  /// In en, this message translates to:
  /// **'Contact'**
  String get contact;

  /// No description provided for @peer.
  ///
  /// In en, this message translates to:
  /// **'Peer'**
  String get peer;

  /// No description provided for @online.
  ///
  /// In en, this message translates to:
  /// **'Online'**
  String get online;

  /// No description provided for @offline.
  ///
  /// In en, this message translates to:
  /// **'Offline'**
  String get offline;

  /// No description provided for @timerOff.
  ///
  /// In en, this message translates to:
  /// **'Off'**
  String get timerOff;

  /// No description provided for @timer15Seconds.
  ///
  /// In en, this message translates to:
  /// **'15s'**
  String get timer15Seconds;

  /// No description provided for @timer1Minute.
  ///
  /// In en, this message translates to:
  /// **'1m'**
  String get timer1Minute;

  /// No description provided for @timer5Minutes.
  ///
  /// In en, this message translates to:
  /// **'5m'**
  String get timer5Minutes;

  /// No description provided for @timer1Hour.
  ///
  /// In en, this message translates to:
  /// **'1h'**
  String get timer1Hour;

  /// No description provided for @timer1Day.
  ///
  /// In en, this message translates to:
  /// **'1d'**
  String get timer1Day;

  /// No description provided for @messageReference.
  ///
  /// In en, this message translates to:
  /// **'message {id}'**
  String messageReference(String id);

  /// No description provided for @errorPinTooShort.
  ///
  /// In en, this message translates to:
  /// **'Choose a PIN with at least 6 digits.'**
  String get errorPinTooShort;

  /// No description provided for @errorMlKemMissing.
  ///
  /// In en, this message translates to:
  /// **'Secure hybrid keys are unavailable. Update the app or try again later.'**
  String get errorMlKemMissing;

  /// No description provided for @errorNetworkUnavailable.
  ///
  /// In en, this message translates to:
  /// **'Could not reach the secure network. Check your connection and try again.'**
  String get errorNetworkUnavailable;

  /// No description provided for @errorPrekeyBundleRegenerateRequired.
  ///
  /// In en, this message translates to:
  /// **'Your secure session keys need refreshing. Reopen the app and try again.'**
  String get errorPrekeyBundleRegenerateRequired;

  /// No description provided for @errorUsernameUnavailable.
  ///
  /// In en, this message translates to:
  /// **'That username is already taken. Choose another one.'**
  String get errorUsernameUnavailable;

  /// No description provided for @errorUsernameNotFound.
  ///
  /// In en, this message translates to:
  /// **'We couldn’t find that username. Check it and try again.'**
  String get errorUsernameNotFound;

  /// No description provided for @errorPairingExpired.
  ///
  /// In en, this message translates to:
  /// **'This device link expired. Generate a fresh QR code and try again.'**
  String get errorPairingExpired;

  /// No description provided for @errorPairingFailed.
  ///
  /// In en, this message translates to:
  /// **'Could not complete device pairing. Try again with a fresh QR code.'**
  String get errorPairingFailed;

  /// No description provided for @errorInvalidContactQr.
  ///
  /// In en, this message translates to:
  /// **'That QR code does not contain a valid Ghost contact.'**
  String get errorInvalidContactQr;

  /// No description provided for @errorNameRequired.
  ///
  /// In en, this message translates to:
  /// **'Enter a name to continue.'**
  String get errorNameRequired;

  /// No description provided for @errorCameraUnavailable.
  ///
  /// In en, this message translates to:
  /// **'Camera access is unavailable. Check camera permissions.'**
  String get errorCameraUnavailable;

  /// No description provided for @errorQrUnavailable.
  ///
  /// In en, this message translates to:
  /// **'Your QR code is not available yet.'**
  String get errorQrUnavailable;

  /// No description provided for @errorGeneric.
  ///
  /// In en, this message translates to:
  /// **'Something went wrong. Please try again.'**
  String get errorGeneric;

  /// No description provided for @onboardingIdentityTitle.
  ///
  /// In en, this message translates to:
  /// **'Create your identity'**
  String get onboardingIdentityTitle;

  /// No description provided for @onboardingSecurityTitle.
  ///
  /// In en, this message translates to:
  /// **'Security check'**
  String get onboardingSecurityTitle;

  /// No description provided for @onboardingReadyTitle.
  ///
  /// In en, this message translates to:
  /// **'You’re ready'**
  String get onboardingReadyTitle;

  /// No description provided for @contactAddTitle.
  ///
  /// In en, this message translates to:
  /// **'Add contact'**
  String get contactAddTitle;

  /// No description provided for @contactUsernameTab.
  ///
  /// In en, this message translates to:
  /// **'Username'**
  String get contactUsernameTab;

  /// No description provided for @contactQrTab.
  ///
  /// In en, this message translates to:
  /// **'QR code'**
  String get contactQrTab;

  /// No description provided for @contactPasteLinkTab.
  ///
  /// In en, this message translates to:
  /// **'Paste link'**
  String get contactPasteLinkTab;

  /// No description provided for @devicesTitle.
  ///
  /// In en, this message translates to:
  /// **'Your devices'**
  String get devicesTitle;

  /// No description provided for @devicesPairingWaiting.
  ///
  /// In en, this message translates to:
  /// **'Waiting for the new device to scan…'**
  String get devicesPairingWaiting;

  /// No description provided for @devicesPairingApproved.
  ///
  /// In en, this message translates to:
  /// **'Device approved and linked.'**
  String get devicesPairingApproved;

  /// No description provided for @devicesPairingFailed.
  ///
  /// In en, this message translates to:
  /// **'Pairing expired or failed. Generate a new QR code.'**
  String get devicesPairingFailed;

  /// No description provided for @devicesPairingExpires.
  ///
  /// In en, this message translates to:
  /// **'QR expires in {minutes}:{seconds}'**
  String devicesPairingExpires(String minutes, String seconds);
}

class _AppLocalizationsDelegate
    extends LocalizationsDelegate<AppLocalizations> {
  const _AppLocalizationsDelegate();

  @override
  Future<AppLocalizations> load(Locale locale) {
    return SynchronousFuture<AppLocalizations>(lookupAppLocalizations(locale));
  }

  @override
  bool isSupported(Locale locale) =>
      <String>['ar', 'en', 'es', 'fr'].contains(locale.languageCode);

  @override
  bool shouldReload(_AppLocalizationsDelegate old) => false;
}

AppLocalizations lookupAppLocalizations(Locale locale) {
  // Lookup logic when only language code is specified.
  switch (locale.languageCode) {
    case 'ar':
      return AppLocalizationsAr();
    case 'en':
      return AppLocalizationsEn();
    case 'es':
      return AppLocalizationsEs();
    case 'fr':
      return AppLocalizationsFr();
  }

  throw FlutterError(
    'AppLocalizations.delegate failed to load unsupported locale "$locale". This is likely '
    'an issue with the localizations generation tool. Please file an issue '
    'on GitHub with a reproducible sample app and the gen-l10n configuration '
    'that was used.',
  );
}
