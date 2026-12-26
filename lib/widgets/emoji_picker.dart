import 'package:material_ui/material_ui.dart';

class EmojiPickerWidget extends StatelessWidget {
  final TextEditingController controller;
  final VoidCallback onEmojiSelected;
  const EmojiPickerWidget({super.key, required this.controller, required this.onEmojiSelected});

  static const _emojis = [
    '😀','😃','😄','😁','😅','😂','🤣','😊','😇','🙂','😉','😌','😍','🥰','😘','😗','😙','😚','😋','😛','😜','🤪','😝','🤑','🤗','🤭','🤫','🤔','🤐','🤨','😐','😑','😶','😏','😒','🙄','😬','😮','😯','😲','😳','🥺','😦','😧','😨','😰','😥','😢','😭','😱','😖','😣','😞','😓','😩','😫','🥱','😤','😡','😠','🤬','😈','👿','💀','☠','💩','🤡','👹','👺','👻','👽','👾','🤖','😺','😸','😹','😻','😼','😽','🙀','😿','😾','🙈','🙉','🙊','💋','💌','💘','💝','💖','💗','💓','💞','💕','💟','❣','💔','❤','🧡','💛','💚','💙','💜','🤎','🖤','🤍','💯','💢','💥','💫','💦','💨','🕳','💣','💬','👁‍🗨','🗨','🗯','💭','💤'
  ];

  @override
  Widget build(BuildContext context) {
    return Container(
      height: 250,
      color: Theme.of(context).colorScheme.surfaceContainerHighest,
      child: GridView.builder(
        gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(crossAxisCount: 8, childAspectRatio: 1.2),
        itemCount: _emojis.length,
        itemBuilder: (_, i) => GestureDetector(
          onTap: () {
            final text = controller.text;
            final sel = controller.selection;
            final start = sel.start.clamp(0, text.length);
            final end = sel.end.clamp(0, text.length);
            controller.text = text.replaceRange(start, end, _emojis[i]);
            controller.selection = TextSelection.collapsed(offset: start + _emojis[i].length);
            onEmojiSelected();
          },
          child: Center(child: Text(_emojis[i], style: const TextStyle(fontSize: 24))),
        ),
      ),
    );
  }
}
