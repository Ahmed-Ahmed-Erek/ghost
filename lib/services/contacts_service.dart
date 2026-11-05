import 'package:fast_contacts/fast_contacts.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:permission_handler/permission_handler.dart';

class NativeContact {
  final String displayName;
  final String? phoneNumber;
  final String? avatar;
  final bool isAppUser;

  NativeContact({
    required this.displayName,
    this.phoneNumber,
    this.avatar,
    this.isAppUser = false,
  });
}

final contactsServiceProvider = Provider<ContactsService>((ref) => ContactsService());

class ContactsService {
  Future<bool> requestPermission() async {
    final status = await Permission.contacts.request();
    return status.isGranted;
  }

  Future<List<NativeContact>> getPhoneContacts() async {
    final hasPermission = await requestPermission();
    if (!hasPermission) return [];

    try {
      // fast_contacts يستخدم دالة ثابتة بسيطة
      final contacts = await FastContacts.getAllContacts();
      final List<NativeContact> result = [];
      for (final contact in contacts) {
        final phone = contact.phones.isNotEmpty ? contact.phones.first.number : null;
        if (phone != null) {
          result.add(NativeContact(
            displayName: contact.displayName,
            phoneNumber: phone,
          ));
        }
      }
      return result;
    } catch (e) {
      return [];
    }
  }

  Future<List<String>> getAppUserPhoneNumbers() async {
    // crashing via UnsupportedError. Callers get graceful degradation.
    return [];
  }
}
