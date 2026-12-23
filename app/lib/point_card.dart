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
      here: ('Use this view', Icons.center_focus_strong_outlined),
      controls: (i) => [
        dial(i, 'yaw', 'Sideways', -180, 180, deg),
        dial(i, 'pitch', 'Up and down', -90, 90, deg),
        dial(i, 'roll', 'Tilt', -180, 180, deg),
        dial(i, 'zoom', 'Zoom', -3, 3, (v) => times(exp2(v))),
      ],
    );
  }
}

class _Card extends StatefulWidget {
  const _Card(this.s, this.list, {required this.name, required this.eases, required this.save, required this.add, required this.controls, this.here});
  final Session s;
  final List<Json> list;
  final String name;
  final Map<String?, String> eases;
  final ValueChanged<List<Json>> save;
  final VoidCallback add;
  final List<Widget> Function(int i) controls;

  /// What the button does on a point, instead of adding one.
  final (String, IconData)? here;

  @override
  State<_Card> createState() => _CardState();
}

/// Always the same height, whatever the playhead does: between two points it shows the one that
/// counts there, and while the video plays it stays as it was.
class _CardState extends State<_Card> {
  double _photo = 0;
  Session get s => widget.s;
  List<Json> get list => widget.list;

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: s.status,
    builder: (context, st, _) {
      final still = !st.playing && !st.recording;
      if (still) _photo = st.photo;
      final here = atPlayhead(list, _photo);
      final i = here >= 0 ? here : math.max(0, list.lastIndexWhere((p) => num_(p['f']) <= _photo));
      final before = list.lastWhere((p) => num_(p['f']) < _photo - 0.5, orElse: () => const {});
      final after = list.firstWhere((p) => num_(p['f']) > _photo + 0.5, orElse: () => const {});
      Widget jump(IconData icon, String tip, Json to) => IconButton(tooltip: tip, onPressed: to.isEmpty ? null : () => s.seekPhoto(num_(to['f'])), icon: Icon(icon));
      final (label, icon) = here >= 0 && widget.here != null ? widget.here! : ('Add here', Icons.add);
      return IgnorePointer(
        ignoring: !still,
        child: Opacity(
          opacity: still ? 1 : 0.45,
          child: Container(
            padding: const EdgeInsets.fromLTRB(10, 0, 10, 8),
            decoration: BoxDecoration(border: Border.all(color: Tone.ridge), borderRadius: BorderRadius.circular(8)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    jump(Icons.chevron_left, 'The ${widget.name} before', before),
                    Expanded(
                      child: Text(
                        list.isEmpty ? 'No ${widget.name}s yet' : '${widget.name[0].toUpperCase()}${widget.name.substring(1)} ${i + 1} of ${list.length}',
                        textAlign: TextAlign.center,
                        style: TextStyle(fontSize: 14, fontWeight: FontWeight.w600, color: here >= 0 ? Tone.lamp : null),
                      ),
                    ),
                    jump(Icons.chevron_right, 'The next ${widget.name}', after),
                  ],
                ),
                if (list.isNotEmpty) ...[...widget.controls(i), _place(i)],
                Row(
                  children: [
                    SmallButton(label, here >= 0 && widget.here == null ? null : widget.add, icon: icon),
                    const Spacer(),
                    if (list.isNotEmpty)
                      ListIcon(Icons.delete_outline, 'Remove this ${widget.name}', () {
                        widget.save([...list]..removeAt(i));
                        s.settle();
                      }),
                    if (list.length > 1)
                      ListIcon(Icons.delete_sweep_outlined, 'Remove all', () {
                        final n = list.length;
                        widget.save([]);
                        s.settle();
                        s.notice.value = '$n ${widget.name}s removed. Undo brings them back.';
                      }),
                  ],
                ),
              ],
            ),
          ),
        ),
      );
    },
  );

  /// Which photo it is on, moved one at a time with the playhead along, and how it goes on.
  Widget _place(int i) {
    final m = s.model!;
    final f = num_(list[i]['f']);
    final lo = i > 0 ? num_(list[i - 1]['f']) + 1 : m.from.toDouble();
    final hi = i + 1 < list.length ? num_(list[i + 1]['f']) - 1 : m.to - 1.0;
    Widget step(IconData icon, String tip, double to) => IconButton(
      tooltip: tip,
      onPressed: to < lo || to > hi
          ? null
          : () {
              widget.save([...list]..[i] = {...list[i], 'f': to});
              s.seekPhoto(to);
            },
      icon: Icon(icon, size: 20),
    );
    final last = i == list.length - 1;
    return Row(
      children: [
        step(Icons.remove, 'A photo earlier', (f - 1).ceilToDouble()),
        Text('Photo ${f.round() + 1}', style: digits.copyWith(fontSize: 13)),
        step(Icons.add, 'A photo later', (f + 1).floorToDouble()),
        const Spacer(),
        Tooltip(
          message: 'How it gets to the next one',
          child: DropdownButton<String?>(
            value: list[i]['ease'] as String?,
            underline: const SizedBox(),
            // Closed, the little curve says enough.
            selectedItemBuilder: (_) => [for (final e in widget.eases.keys) Center(child: EaseIcon(e, last: last, color: last ? null : Tone.snow))],
            items: [
              for (final e in widget.eases.entries)
                DropdownMenuItem(
                  value: e.key,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      EaseIcon(e.key),
                      const SizedBox(width: 8),
                      Text(e.value, style: const TextStyle(fontSize: 13)),
                    ],
                  ),
                ),
            ],
            // The last one has nothing to go to.
            onChanged: last
                ? null
                : (v) {
                    final p = {...list[i]};
                    v == null ? p.remove('ease') : p['ease'] = v;
                    widget.save([...list]..[i] = p);
                    s.settle();
                  },
          ),
        ),
      ],
    );
  }
}
