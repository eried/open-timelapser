/// `opentimelapser --bench` opens the latest project, plays it and prints how evenly the
/// pictures came. With a folder, `opentimelapser <folder> --bench` opens its first photo set.
library;

import 'dart:io';

import 'package:flutter/scheduler.dart';

import 'session.dart';

Future<void> bench(Session s, {bool folder = false}) async {
  while (folder && s.sets == null) {
    await Future<void>.delayed(const Duration(milliseconds: 100));
  }
  if (folder && s.sets!.isNotEmpty) {
    s.run('open', {'set': s.sets!.first['id']});
  } else if (s.projects.isEmpty) {
    return stdout.writeln('Open a project first.');
  } else {
    s.run('open', {'project': s.projects.first['id']});
  }
  while (s.model == null || s.model!.busy) {
    await Future<void>.delayed(const Duration(milliseconds: 100));
  }
  for (final (name, patch) in [
    (
      'vertical',
      {
        'view': {'projection': 'flat', 'aspect': 9 / 16},
      },
    ),
    (
      '16:9',
      {
        'view': {'projection': 'flat', 'aspect': 16 / 9},
      },
    ),
    ('16:9 with flow', {'blend': 'flow'}),
    (
      '16:9 with all effects',
      {
        'blend': 'crossfade',
        'fx': {'star_trails': 60, 'denoise': 3, 'remove_passing': true, 'clock': true},
      },
    ),
  ]) {
    s.edit(patch);
    s.seekPhoto(s.model!.from.toDouble());
    await Future<void>.delayed(const Duration(seconds: 2));
    final frames = <FrameTiming>[];
    void note(List<FrameTiming> t) => frames.addAll(t);
    s.run('play', {'on': true});
    await Future<void>.delayed(const Duration(milliseconds: 500));
    SchedulerBinding.instance.addTimingsCallback(note);
    s.run('bench', {'on': true});
    await Future<void>.delayed(const Duration(seconds: 12));
    final r = s.run('bench', {'on': false});
    s.run('play', {'on': false});
    await Future<void>.delayed(const Duration(seconds: 1));
    SchedulerBinding.instance.removeTimingsCallback(note);
    final total = [for (final f in frames) (f.buildDuration + f.rasterDuration).inMicroseconds / 1000]..sort();
    stdout.writeln('$name: engine $r');
    if (total.isNotEmpty) stdout.writeln('  screen: ${total.length} frames, half ${total[total.length ~/ 2]} ms, 99% ${total[total.length * 99 ~/ 100]} ms');
  }
  s.run('undo');
  s.run('undo');
  s.run('undo');
  s.run('undo');
  stdout.writeln('bench done');
}
