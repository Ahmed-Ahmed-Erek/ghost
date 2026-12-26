import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:share_plus/share_plus.dart';
import '../../providers/contacts_provider.dart';
import '../../services/contacts_service.dart';
import '../../services/rust_service.dart';
import 'add_contact_screen.dart';
import '../chats/chat_screen.dart';
import '../invite/invite_screen.dart';
import '../security/safety_number_screen.dart';

class ContactsScreen extends ConsumerStatefulWidget {
  const ContactsScreen({super.key});
  @override ConsumerState<ContactsScreen> createState() => _S();
}
class _S extends ConsumerState<ContactsScreen> {
  List<NativeContact> _phoneContacts = [];
  bool _loadingPhones = false;

  Future<void> _loadPhones() async {
    setState(()=>_loadingPhones=true);
    final svc = ref.read(contactsServiceProvider);
    final list = await svc.getPhoneContacts();
    if (mounted) setState((){ _phoneContacts=list; _loadingPhones=false; });
  }

  @override
  Widget build(BuildContext context) {
    final contacts = ref.watch(contactsProvider);
    return Scaffold(
      appBar: AppBar(title: const Text('Contacts'), actions: [
        IconButton(icon: const Icon(Icons.contacts), tooltip: 'Sync phone', onPressed: _loadPhones),
        IconButton(icon: const Icon(Icons.qr_code), tooltip: 'Invite link', onPressed: () => Navigator.push(context, MaterialPageRoute(builder: (_)=> InviteScreen()))),
      ]),
      body: Column(children: [
        if (_loadingPhones) const LinearProgressIndicator(),
        if (_phoneContacts.isNotEmpty) ...[
          Padding(padding: const EdgeInsets.all(8), child: Row(children:[const Icon(Icons.phone, size:16), const SizedBox(width:6), Text('Phone contacts (${_phoneContacts.length})', style: const TextStyle(fontWeight: FontWeight.bold)) , const Spacer(), TextButton(onPressed: ()=>setState(()=>_phoneContacts=[]), child: const Text('Hide'))])),
          SizedBox(height: 160, child: ListView.builder(itemCount: _phoneContacts.length, itemBuilder: (_,i){
            final pc = _phoneContacts[i];
            return ListTile(dense:true, leading: const CircleAvatar(child: Icon(Icons.person, size:16)), title: Text(pc.displayName), subtitle: Text(pc.phoneNumber ?? ''), trailing: TextButton(child: const Text('Invite'), onPressed: () async { final link = ref.read(rustServiceProvider).buildInviteLink(); if (link.isEmpty) return;
              await SharePlus.instance.share(ShareParams(text: 'Join me on Ghost Sovereign! $link', subject: 'Ghost invite for ${pc.displayName}')); }));
          })),
          const Divider(),
        ],
        Expanded(child: contacts.isEmpty
          ? const Center(child: Text('No Ghost contacts — add via QR or invite'))
          : ListView.builder(
              itemCount: contacts.length,
              itemBuilder: (context, index) {
                final contact = contacts[index];
                return ListTile(
                  leading: CircleAvatar(
                    backgroundColor: contact.isOnline ? Colors.greenAccent : Colors.grey,
                    child: Text(contact.displayName.isNotEmpty ? contact.displayName[0].toUpperCase() : '?'),
                  ),
                  title: Text(contact.displayName),
                  subtitle: Text(contact.isOnline ? 'Uses Ghost • tap to chat' : 'Ghost peer • tap to verify'),
                  trailing: Row(mainAxisSize: MainAxisSize.min, children: [
                    IconButton(icon: const Icon(Icons.verified_user, size:18), tooltip: 'Safety number', onPressed: ()=> Navigator.push(context, MaterialPageRoute(builder: (_)=> SafetyNumberScreen(peerId: contact.peerId, peerName: contact.displayName)))),
                    contact.isOnline
                      ? const Icon(Icons.chat, color: Colors.greenAccent)
                      : IconButton(icon: const Icon(Icons.share), onPressed: () => Navigator.push(context, MaterialPageRoute(builder: (_) => InviteScreen(peerId: contact.peerId))), tooltip: 'Invite'),
                  ]),
                  onTap: () {
                    if (contact.isOnline) {
                      Navigator.push(context, MaterialPageRoute(builder: (_) => ChatScreen(peerId: contact.peerId, peerName: contact.displayName)));
                    } else {
                      Navigator.push(context, MaterialPageRoute(builder: (_)=> SafetyNumberScreen(peerId: contact.peerId, peerName: contact.displayName)));
                    }
                  },
                );
              },
            )),
      ]),
      floatingActionButton: FloatingActionButton(
        onPressed: () => Navigator.push(context, MaterialPageRoute(builder: (_) => const AddContactScreen())),
        child: const Icon(Icons.person_add),
      ),
    );
  }
}
