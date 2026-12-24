/// Folders, videos and songs dropped on the window.
library;

import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;

import 'home.dart';
import 'session.dart';
import 'style.dart';

const _window = MethodChannel('opentimelapser/drop');

/// The folders to look through for what was dropped. Null for a single video or camera clip.
List<String>? foldersOf(List<String> dropped, {bool Function(String) isFolder = FileSystemEntity.isDirectorySync}) {
  final photo = RegExp(r'\.jpe?g$', caseSensitive: false);
  if (dropped.length == 1 && !isFolder(dropped[0]) && !photo.hasMatch(dropped[0])) return null;
  return {for (final d in dropped) isFolder(d) ? d : p.dirname(d)}.toList();
}

/// Opens what is dropped on the window, and shows where it will go while it is held.
class Drops extends StatefulWidget {
  const Drops(this.s, {super.key, required this.child});
  final Session s;
  final Widget child;
  @override
  State<Drops> createState() => _DropsState();
}

class _DropsState extends State<Drops> {
  Session get s => widget.s;
  bool _held = false;

  @override
  void initState() {
    super.initState();
    _window.setMethodCallHandler((c) async {
      // A question on top comes first.
      final free = mounted && (ModalRoute.of(context)?.isCurrent ?? true);
      if (c.method == 'over') setState(() => _held = free && c.arguments == true);
      if (c.method == 'drop' && free) _take(List<String>.from(c.arguments as List));
    });
  }

  @override
  void dispose() {
    _window.setMethodCallHandler(null);
    super.dispose();
  }

  void _take(List<String> dropped) {
    final folders = foldersOf(dropped);
    if (s.model != null) {
      if (folders != null) {
        s.notice.value = 'To open something else, go back to All projects first.';
        return;
      }
      s.panelAsked.value = 'speed';
      s.tool('song', 'Finding the beats', {'path': dropped[0]});
    } else if (folders == null) {
      unawaited(VideoImport.show(context, s, dropped[0]));
    } else if (!s.scanning) {
      s.scan(folders);
    }
  }

  @override
  Widget build(BuildContext context) => Stack(
    fit: StackFit.expand,
    children: [
      widget.child,
      if (_held)
        IgnorePointer(
          child: Container(
            decoration: BoxDecoration(border: Border.all(color: Tone.lamp, width: 3)),
            alignment: Alignment.bottomCenter,
            padding: const EdgeInsets.all(24),
            child: Container(
              decoration: BoxDecoration(color: Tone.lamp, borderRadius: BorderRadius.circular(7)),
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 9),
              child: Text(s.model == null ? 'Drop a folder, a video or an Osmo clip' : 'Drop a song', style: TextStyle(color: onLamp, fontWeight: FontWeight.w600)),
            ),
          ),
        ),
    ],
  );
}
