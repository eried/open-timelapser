/// On a phone, points and keyframes are changed right in their panel, with the picture and the
/// lane in view: the playhead says which one.
library;

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'ease.dart';
import 'engine.dart';
import 'session.dart';
import 'style.dart';

/// Where in [list] the playhead stands, the nearest within half a photo, or -1.
int atPlayhead(List<Json> list, double photo) {
  var (best, far) = (-1, 0.5);
  for (final (i, p) in list.indexed) {
    final d = (num_(p['f']) - photo).abs();
    if (d <= far) (best, far) = (i, d);
  }
  return best;
}

/// The point of the Timing lane at the playhead.
class PointCard extends StatelessWidget {
  const PointCard(this.s, {super.key});
  final Session s;

  @override
  Widget build(BuildContext context) {
    final m = s.model!;
    final list = [for (final p in m.speed['points'] as List) Map<String, dynamic>.from(p as Map)];
    void save(List<Json> l) {
      l.sort((a, b) => num_(a['f']).compareTo(num_(b['f'])));
      s.edit({
        'speed': {'enabled': true, 'points': l},
      }, label: 'timing');
    }

    return _Card(
      s,
      list,
      name: 'point',
      eases: eases,
      save: save,
      add: () {
        final f = s.status.value.photo.roundToDouble().clamp(m.from.toDouble(), m.to - 1.0);
        // It starts at the speed the curve has there, so adding it changes nothing yet.
        final c = s.curves?.speed;
        final v = c == null || c.isEmpty ? 1.0 : c[(f / math.max(1, m.count - 1) * (c.length - 1)).round().clamp(0, c.length - 1)];
        save([
          ...list,
          {'f': f, 'speed': v.clamp(0.05, 20.0)},
        ]);
        s.settle();
        s.seekPhoto(f);
      },
      controls: (i) => [
        Dial(
          label: 'Speed from here',
          value: log2(num_(list[i]['speed'], 1)).clamp(-3, 3),
          min: -3,
          max: 3,
          reset: 0,
          show: (v) => times(exp2(v)),
          onChanged: (v) => save([...list]..[i] = {...list[i], 'speed': v.abs() < 0.07 ? 1.0 : exp2(v)}),
          onEnd: s.settle,
        ),
      ],
    );
  }
}

/// The keyframe of the Framing lane at the playhead.
class KeyCard extends StatelessWidget {
  const KeyCard(this.s, {super.key});
  final Session s;

  @override
  Widget build(BuildContext context) {
    final list = [for (final k in s.model!.keys) Map<String, dynamic>.from(k)];
    void save(List<Json> l) => s.edit({'keys': l..sort((a, b) => num_(a['f']).compareTo(num_(b['f'])))}, label: 'keyframes');
    Widget dial(int i, String k, String label, double min, double max, String Function(double) show) => Dial(
      label: label,
      value: num_(list[i][k]).clamp(min, max),
      min: min,
      max: max,
      reset: 0,
      show: show,
      onChanged: (v) => save([...list]..[i] = {...list[i], k: v}),
      onEnd: s.settle,
    );
    String deg(double v) => '${v.toStringAsFixed(1)}°';
    return _Card(
      s,
      list,
      name: 'keyframe',
      eases: keyEases,
      save: save,
      add: () => s.run('key_here'),
      controls: (i) => [
        Align(
          alignment: Alignment.centerLeft,
          child: SmallButton('Use this view', () => s.run('key_here'), icon: Icons.center_focus_strong_outlined),
        ),
        dial(i, 'yaw', 'Sideways', -180, 180, deg),
        dial(i, 'pitch', 'Up and down', -90, 90, deg),
        dial(i, 'roll', 'Tilt', -180, 180, deg),
        dial(i, 'zoom', 'Zoom', -3, 3, (v) => times(exp2(v))),
      ],
    );
  }
}

class _Card extends StatelessWidget {
  const _Card(this.s, this.list, {required this.name, required this.eases, required this.save, required this.add, required this.controls});
  final Session s;
  final List<Json> list;
  final String name;
  final Map<String?, String> eases;
  final ValueChanged<List<Json>> save;
  final VoidCallback add;
  final List<Widget> Function(int i) controls;

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: s.status,
    builder: (context, st, _) {
      final i = atPlayhead(list, st.photo);
      final before = list.lastWhere((p) => num_(p['f']) < st.photo - 0.5, orElse: () => const {});
      final after = list.firstWhere((p) => num_(p['f']) > st.photo + 0.5, orElse: () => const {});
      Widget jump(IconData icon, String tip, Json to) => IconButton(tooltip: tip, onPressed: to.isEmpty ? null : () => s.seekPhoto(num_(to['f'])), icon: Icon(icon));
      return Container(
        padding: const EdgeInsets.fromLTRB(10, 2, 10, 10),
        decoration: BoxDecoration(border: Border.all(color: Tone.ridge), borderRadius: BorderRadius.circular(8)),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                jump(Icons.chevron_left, 'The $name before', before),
                Expanded(
                  child: Text(
                    list.isEmpty
                        ? 'No ${name}s yet'
                        : i < 0
                        ? '${list.length} ${name}s, none here'
                        : '${name[0].toUpperCase()}${name.substring(1)} ${i + 1} of ${list.length}',
                    textAlign: TextAlign.center,
                    style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600),
                  ),
                ),
                jump(Icons.chevron_right, 'The next $name', after),
              ],
            ),
            if (i < 0)
              Center(
                child: SmallButton('Add a $name here', st.playing ? null : add, icon: Icons.add),
              )
            else ...[
              ...controls(i),
              _photo(i),
              if (i < list.length - 1)
                Row(
                  children: [
                    const Expanded(child: Text('To the next one', style: TextStyle(fontSize: 13))),
                    DropdownButton<String?>(
                      value: list[i]['ease'] as String?,
                      underline: const SizedBox(),
                      items: [
                        for (final e in eases.entries)
                          DropdownMenuItem(
                            value: e.key,
                            child: Row(
                              children: [
                                EaseIcon(e.key),
                                const SizedBox(width: 8),
                                Text(e.value, style: const TextStyle(fontSize: 13)),
                              ],
                            ),
                          ),
                      ],
                      onChanged: (v) {
                        final p = {...list[i]};
                        v == null ? p.remove('ease') : p['ease'] = v;
                        save([...list]..[i] = p);
                        s.settle();
                      },
                    ),
                  ],
                ),
              const SizedBox(height: 4),
              Wrap(
                spacing: 8,
                children: [
                  SmallButton('Remove', () {
                    save([...list]..removeAt(i));
                    s.settle();
                  }, icon: Icons.close),
                  if (list.length > 1)
                    SmallButton('Remove all', () {
                      save([]);
                      s.settle();
                      s.notice.value = '${list.length} ${name}s removed. Undo brings them back.';
                    }, icon: Icons.delete_outline),
                ],
              ),
            ],
          ],
        ),
      );
    },
  );

  /// Moves it a photo at a time. The playhead goes along.
  Widget _photo(int i) {
    final m = s.model!;
    final f = num_(list[i]['f']);
    final lo = i > 0 ? num_(list[i - 1]['f']) + 1 : m.from.toDouble();
    final hi = i + 1 < list.length ? num_(list[i + 1]['f']) - 1 : m.to - 1.0;
    Widget step(IconData icon, String tip, double to) => IconButton(
      tooltip: tip,
      onPressed: to < lo || to > hi
          ? null
          : () {
              save([...list]..[i] = {...list[i], 'f': to});
              s.seekPhoto(to);
            },
      icon: Icon(icon, size: 20),
    );
    return Row(
      children: [
        const Expanded(child: Text('Photo', style: TextStyle(fontSize: 13))),
        step(Icons.remove, 'A photo earlier', (f - 1).ceilToDouble()),
        Text('${f.round() + 1}', style: digits.copyWith(fontSize: 14)),
        step(Icons.add, 'A photo later', (f + 1).floorToDouble()),
      ],
    );
  }
}
