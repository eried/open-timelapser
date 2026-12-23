/// Says what is missing for videos, and how to get it. Only Linux ever needs it.
library;

import 'package:flutter/services.dart' show Clipboard, ClipboardData;
import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'session.dart';
import 'style.dart';

/// Null when videos work here. Otherwise the command that installs FFmpeg, or an empty text
/// when this system's is not known.
String? mediaMissing(Session s) {
  try {
    if (s.engine.call('media') case {'ready': false, 'install': final Object? how}) return how as String? ?? '';
  } on EngineError {
    // An engine that can't say is taken to work.
  }
  return null;
}

class MediaNote extends StatefulWidget {
  const MediaNote(this.s, {super.key, this.onReady});
  final Session s;
  final VoidCallback? onReady;
  @override
  State<MediaNote> createState() => _MediaNoteState();
}

class _MediaNoteState extends State<MediaNote> {
  late String? _how = mediaMissing(widget.s);
  bool _again = false;

  void _check() {
    setState(() {
      _how = mediaMissing(widget.s);
      _again = true;
    });
    if (_how == null) widget.onReady?.call();
  }

  @override
  Widget build(BuildContext context) {
    final how = _how;
    if (how == null) return const SizedBox();
    return Container(
      margin: const EdgeInsets.only(top: 16),
      padding: const EdgeInsets.fromLTRB(14, 12, 10, 8),
      decoration: BoxDecoration(color: Tone.slate, borderRadius: BorderRadius.circular(7)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(_again ? 'FFmpeg is still missing' : 'Saving and opening videos needs FFmpeg', style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600)),
          const SizedBox(height: 2),
          Quiet(how.isEmpty ? 'It is free, and your system\'s software store has it. Everything else works without it.' : 'It is free. Run this in a terminal. Everything else works without it.'),
          if (how.isNotEmpty) ...[const SizedBox(height: 8), SelectableText(how, style: const TextStyle(fontFamily: 'monospace', fontSize: 13.5))],
          const SizedBox(height: 4),
          Wrap(
            children: [
              if (how.isNotEmpty) TextButton(onPressed: () => Clipboard.setData(ClipboardData(text: how)), child: const Text('Copy')),
              TextButton(onPressed: _check, child: const Text('Check again')),
            ],
          ),
        ],
      ),
    );
  }
}
