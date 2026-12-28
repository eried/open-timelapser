/// Every photo at a glance, beside the picture: tick photos in or out, review doubtful ones,
/// and choose how each gap is filled. It stays open while the rest of the app is used.
library;

import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'device.dart';
import 'engine.dart';
import 'gap_explorer.dart';
import 'panels.dart' show AiProgress, gapNames, reasonOf;
import 'session.dart';
import 'style.dart';

enum _Show { all, review, out, gaps }

/// Where a photo stands.
enum PhotoState {
  used,
  review,
  outByApp,
  outByYou,
  away,
  broken;

  IconData get icon => switch (this) {
    used => Icons.check_circle_outline,
    review => Icons.help_outline,
    outByApp => Icons.block,
    outByYou => Icons.remove_circle_outline,
    away => Icons.link_off,
    broken => Icons.broken_image_outlined,
  };
  Color get color => switch (this) {
    used => Tone.aurora,
    review => Tone.lamp,
    outByApp => Tone.brake,
    outByYou => Tone.fog,
    away => Tone.fog,
    broken => Tone.brake,
  };
  String get words => switch (this) {
    used => 'In the video',
    review => 'To review',
    outByApp => 'Left out by the app',
    outByYou => 'Left out by you',
    away => 'Not there',
    broken => 'Damaged file',
  };
}

PhotoState stateOf(Session s, Model m, int i) {
  final f = s.frames!;
  if (i < f.verdicts.length && f.verdicts[i]['reason'] == 'unreadable') return f.away.contains(i) ? PhotoState.away : PhotoState.broken;
  if (i >= f.used.length || f.used[i]) return m.review.contains(i) ? PhotoState.review : PhotoState.used;
  return m.decisions['$i'] == false ? PhotoState.outByYou : PhotoState.outByApp;
}

class PhotoManager extends StatefulWidget {
  const PhotoManager(this.s, {super.key});
  final Session s;
  @override
  State<PhotoManager> createState() => _PhotoManagerState();
}

class _PhotoManagerState extends State<PhotoManager> {
  _Show _show = _Show.all;
  int _asked = -1;
  final _chosen = <int>{};

  /// The photo to scroll to, once.
  int? _find;
  final _scroll = ScrollController();

  /// How many photos the grid has across, and how high a row is.
  int _across = 1;
  double _high = 1;

  /// The photo at the playhead. Only its mark is drawn again when it changes.
  final _here = ValueNotifier(0);
  void _moved() => _here.value = s.status.value.photo.round();

  @override
  void initState() {
    super.initState();
    _moved();
    s.status.addListener(_moved);
    s.managerWalk = _walk;
  }

  @override
  void dispose() {
    s.status.removeListener(_moved);
    if (s.managerWalk == _walk) s.managerWalk = s.managerPick = null;
    _here.dispose();
    _scroll.dispose();
    super.dispose();
  }

  int? _anchor;
  Session get s => widget.s;

  List<int> _list(Model m) {
    final f = s.frames;
    if (f == null) return const [];
    final n = math.min(m.count, f.used.length);
    return switch (_show) {
      _Show.all => [for (var i = 0; i < n; i++) i],
      _Show.review => m.review,
      _Show.out => [
        for (var i = 0; i < n; i++)
          if (!f.used[i]) i,
      ],
      _Show.gaps => const [],
    };
  }

  /// On a phone, holding a photo starts picking several: taps then add or take away one, and
  /// holding another takes everything between them.
  bool _many = false;

  /// Nothing is picked, and picking begins anew.
  void _none() {
    _chosen.clear();
    _many = false;
    _anchor = s.managerPick = null;
  }

  void _hold(int i, List<int> list) {
    HapticFeedback.selectionClick();
    setState(() {
      final (a, b) = (_many && _anchor != null ? list.indexOf(_anchor!) : -1, list.indexOf(i));
      if (!_many) _chosen.clear();
      a >= 0 && b >= 0 ? _chosen.addAll(list.sublist(math.min(a, b), math.max(a, b) + 1)) : _chosen.add(i);
      _many = true;
      _anchor = i;
    });
  }

  /// The arrow keys go through the photos listed here, not through the whole night.
  bool _walk(int photos, int rows) {
    final m = s.model;
    final list = m == null ? const <int>[] : _list(m);
    if (list.isEmpty) return false;
    final at = s.managerPick ?? _here.value;
    // From the photo it stands on, or from between two when that one is not listed.
    final next = list.indexWhere((i) => i >= at);
    final k = next < 0 ? list.length : next;
    final by = photos + rows * _across;
    final to = (k < list.length && list[k] == at || by < 0 ? k + by : k + by - 1).clamp(0, list.length - 1);
    setState(() {
      _none();
      _chosen.add(list[to]);
      _anchor = list[to];
    });
    _go(list[to]);
    if (_scroll.hasClients) {
      final p = _scroll.position;
      // As little as it takes, with the space around the photos.
      final high = to ~/ _across * _high;
      final low = high + _high + 10 - p.viewportDimension;
      p.jumpTo(p.pixels.clamp(low, math.max<double>(low, high)).clamp(0.0, p.maxScrollExtent));
    }
    return true;
  }

  /// Goes to a photo. One that is not in the video is shown by itself.
  void _go(int i) {
    s.seekPhoto(i.toDouble());
    s.managerPick = i;
    final m = s.model!;
    final there = const [PhotoState.broken, PhotoState.away].every((x) => stateOf(s, m, i) != x);
    if (there && (!s.used(i) || !m.inside(i))) s.peek.value = i;
  }

  void _tap(int i, List<int> list) {
    final keys = HardwareKeyboard.instance;
    setState(() {
      if (keys.isShiftPressed && _anchor != null) {
        final (a, b) = (list.indexOf(_anchor!), list.indexOf(i));
        if (a >= 0 && b >= 0) _chosen.addAll(list.sublist(math.min(a, b), math.max(a, b) + 1));
      } else if (keys.isControlPressed || keys.isMetaPressed || _many && _chosen.isNotEmpty) {
        _chosen.contains(i) ? _chosen.remove(i) : _chosen.add(i);
        _anchor = i;
      } else {
        _many = false;
        _chosen
          ..clear()
          ..add(i);
        _anchor = i;
      }
    });
    _go(i);
    if (_chosen.length != 1) s.managerPick = null;
  }

  /// true keeps, false leaves out, null goes back to what the app decided.
  void _decide(Iterable<int> photos, bool? keep) => s.edit({
    'decisions': {for (final i in photos) '$i': keep},
  });

  @override
  Widget build(BuildContext context) {
    final m = s.model;
    if (m == null || s.frames == null) return const SizedBox();
    if (_asked != s.managerAsked) {
      // Opened from a panel section: show what that section was about.
      _asked = s.managerAsked;
      if (s.managerAsked > 0) {
        _show = _Show.values.byName(s.managerShow);
        _none();
      }
    }
    if (s.managerPhoto case final i?) {
      // Asked for one photo, from the timeline.
      s.managerPhoto = null;
      _chosen
        ..clear()
        ..add(i);
      _anchor = i;
      _find = i;
      WidgetsBinding.instance.addPostFrameCallback((_) => mounted && s.model != null ? _go(i) : null);
    }
    final list = _list(m);
    // What was decided and left the list is not picked any more.
    if (_show != _Show.all && _chosen.isNotEmpty) _chosen.retainAll(list);
    final f = s.frames!;
    final out = f.used.where((u) => !u).length;
    final gaps = List<Json>.from((m.raw['gaps'] as List?) ?? const []);
    return ColoredBox(
      color: Tone.slate,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 8, 4, 4),
            child: Row(
              children: [
                const Expanded(
                  child: Text('Photo manager', style: TextStyle(fontSize: 15, fontWeight: FontWeight.w600)),
                ),
                IconButton(tooltip: 'Close the photo manager', onPressed: () => s.showManager(false), icon: const Icon(Icons.close, size: 18)),
              ],
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 14),
            child: Choice<_Show>(
              {_Show.all: 'All ${m.count}', _Show.review: 'To review ${m.review.length}', _Show.out: 'Left out $out', _Show.gaps: 'Gaps ${gaps.length}'},
              _show,
              (v) {
                setState(() {
                  _show = v;
                  _none();
                });
                s.managerFilter(v.name);
              },
            ),
          ),
          const SizedBox(height: 6),
          if (_show != _Show.gaps) _bar(m, list),
          const Divider(height: 1),
          Expanded(child: _show == _Show.gaps ? _gaps(m, gaps) : _grid(m, list)),
        ],
      ),
    );
  }

  static String get _several => onPhone ? 'Tap one to see it, hold to pick several.' : 'Click one to see it, $ctrlKey or Shift to pick several.';

  Widget _bar(Model m, List<int> list) {
    final chosen = [
      for (final i in list)
        if (_chosen.contains(i)) i,
    ];
    final all = SmallButton('Pick all', () => setState(() => _chosen.addAll(list)));
    return Padding(
      padding: const EdgeInsets.fromLTRB(14, 0, 14, 6),
      child: chosen.isEmpty
          ? Row(
              children: [
                Expanded(
                  child: Quiet(switch (_show) {
                    _Show.review => m.review.isEmpty ? 'Nothing to review.' : 'These stay in until you decide. $_several',
                    _Show.out => 'Tick a photo to bring it back.',
                    _ => 'Tick or untick photos. $_several',
                  }),
                ),
                if (_show == _Show.review && list.isNotEmpty) all,
              ],
            )
          : Wrap(
              spacing: 6,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                Text('${chosen.length} picked', style: const TextStyle(fontSize: 13)),
                SmallButton('Use', () => _decide(chosen, true), icon: Icons.check),
                SmallButton('Leave out', () => _decide(chosen, false), icon: Icons.close),
                SmallButton('As the app decided', () => _decide(chosen, null), icon: Icons.restart_alt),
                if (m.ai) _smoothMenu(m, chosen),
                if (_tooFast(m, chosen)) const Quiet('The video is too fast here to show AI pictures.'),
                SmallButton('Pick none', () => setState(_none)),
                if (_show == _Show.review) all,
              ],
            ),
    );
  }

  List<Json> _ranges(Model m) => [for (final r in (m.edit['smooth'] as List?) ?? const []) Json.from(r as Map)];

  /// Whether these photos are smoothed, but go by so quickly that nothing between them is seen.
  bool _tooFast(Model m, List<int> chosen) {
    final shown = (m.raw['smooth_shown'] as List?) ?? const [];
    final i = _ranges(m).lastIndexWhere((r) => chosen.first >= (r['from'] as int) && chosen.last <= (r['to'] as int));
    return m.ai && i >= 0 && i < shown.length && shown[i] == 0;
  }

  /// AI pictures between the picked photos, or none.
  Widget _smoothMenu(Model m, List<int> chosen) {
    void set(int per) => s.edit({'smooth': smoothRanges(_ranges(m), chosen.first, chosen.last, per)});

    return PopupMenuButton<int>(
      tooltip: 'Make AI pictures between these photos, for smoother slow parts',
      onSelected: set,
      itemBuilder: (_) => const [
        PopupMenuItem(value: 1, child: Text('1 between each two')),
        PopupMenuItem(value: 3, child: Text('3 between each two')),
        PopupMenuItem(value: 7, child: Text('7 between each two')),
        PopupMenuDivider(),
        PopupMenuItem(value: 0, child: Text('No smoothing')),
      ],
      child: IgnorePointer(child: SmallButton('Smooth with AI', () {}, icon: Icons.auto_awesome)),
    );
  }

  Widget _grid(Model m, List<int> list) {
    if (list.isEmpty) return const Center(child: Quiet('No photos here.'));
    return LayoutBuilder(
      builder: (context, box) {
        // As the grid below lays them out.
        final wide = box.maxWidth - 16;
        _across = math.max(1, (wide / 138).ceil());
        _high = (wide - (_across - 1) * 6) / _across / 1.32 + 6;
        if (_find case final i?) {
          _find = null;
          final to = (list.indexOf(i) ~/ _across) * _high - (box.maxHeight - _high) / 2;
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (_scroll.hasClients) _scroll.jumpTo(to.clamp(0.0, _scroll.position.maxScrollExtent));
          });
        }
        return GridView.builder(
          controller: _scroll,
          padding: const EdgeInsets.all(8),
          gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(maxCrossAxisExtent: 132, childAspectRatio: 1.32, mainAxisSpacing: 6, crossAxisSpacing: 6),
          itemCount: list.length,
          itemBuilder: (context, k) => ValueListenableBuilder(
            valueListenable: _here,
            builder: (context, here, tile) => DecoratedBox(position: DecorationPosition.foreground, decoration: here == list[k] ? _marked : _unmarked, child: tile),
            child: _tile(m, list[k], list),
          ),
        );
      },
    );
  }

  /// Round the photo at the playhead.
  static BoxDecoration get _marked => BoxDecoration(borderRadius: BorderRadius.circular(5), border: Border.all(color: Tone.lamp, width: 2));
  static const _unmarked = BoxDecoration();

  Widget _tile(Model m, int i, List<int> list) {
    final state = stateOf(s, m, i);
    final img = s.thumbs[m.thumb(i)];
    final f = s.frames!;
    final t = i < f.time.length ? DateTime.fromMillisecondsSinceEpoch(f.time[i], isUtc: true) : null;
    final hm = t == null ? '' : '${'${t.hour}'.padLeft(2, '0')}:${'${t.minute}'.padLeft(2, '0')}';
    final why = state == PhotoState.review || state == PhotoState.outByApp ? reasonOf(f.verdicts[i]) : state.words;
    final used = state == PhotoState.used || state == PhotoState.review;
    final smooth = _ranges(m).where((r) => i >= (r['from'] as int) && i <= (r['to'] as int)).lastOrNull;
    return Semantics(
      label: 'Photo ${i + 1}, $hm, $why',
      selected: _chosen.contains(i),
      child: Material(
        color: _chosen.contains(i) ? Tone.twilight.withValues(alpha: 0.35) : Tone.dusk,
        borderRadius: BorderRadius.circular(5),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: () => _tap(i, list),
          onLongPress: onPhone ? () => _hold(i, list) : null,
          child: Opacity(
            opacity: m.inside(i) ? 1 : 0.45,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(
                  child: Stack(
                    fit: StackFit.expand,
                    children: [
                      if (img != null) RawImage(image: img, fit: BoxFit.cover) else ColoredBox(color: Tone.ridge),
                      if (!used) ColoredBox(color: Colors.black.withValues(alpha: 0.55)),
                      Positioned(
                        left: 0,
                        top: 0,
                        child: SizedBox(
                          width: 30,
                          height: 30,
                          child: Checkbox(
                            value: used,
                            visualDensity: VisualDensity.compact,
                            semanticLabel: used ? 'In the video' : 'Left out',
                            onChanged: state == PhotoState.broken || state == PhotoState.away ? null : (v) => _decide([i], v == true ? (f.verdicts[i]['state'] == 'out' ? true : null) : false),
                          ),
                        ),
                      ),
                      if (smooth != null)
                        Positioned(
                          right: 4,
                          bottom: 4,
                          child: Tooltip(
                            message: 'Smoothed with AI: ${smooth['per']} pictures between each two photos',
                            child: Container(
                              decoration: BoxDecoration(color: Tone.dusk.withValues(alpha: 0.85), borderRadius: BorderRadius.circular(3)),
                              padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 1),
                              child: Text('AI ${smooth['per']}', style: TextStyle(fontSize: 10, color: Tone.lamp)),
                            ),
                          ),
                        ),
                      if (state != PhotoState.used)
                        Positioned(
                          right: 4,
                          top: 4,
                          child: Container(
                            decoration: BoxDecoration(color: Tone.dusk, shape: BoxShape.circle),
                            padding: const EdgeInsets.all(2),
                            child: Icon(state.icon, size: 15, color: state.color),
                          ),
                        ),
                    ],
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.fromLTRB(6, 3, 6, 4),
                  child: Text(
                    state == PhotoState.used ? '${i + 1}  $hm' : '${i + 1}  $why',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(fontSize: 11, color: state == PhotoState.used ? Tone.fog : state.color, fontFeatures: digits.fontFeatures),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _gaps(Model m, List<Json> gaps) {
    if (gaps.isEmpty) return const Center(child: Quiet('No gaps: every photo in the section is used.'));
    final auto = gapNames[m.gapWay] ?? gapNames['blend'];
    return ListView(
      padding: const EdgeInsets.all(12),
      children: [
        Quiet('Where photos were left out. Auto fills up to 3 missing photos ($auto) and skips longer gaps.'),
        AiProgress(s),
        const SizedBox(height: 8),
        for (final g in gaps)
          Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    Expanded(
                      child: InkWell(
                        onTap: () => s.seekPhoto(num_(g['at']) - 1),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(vertical: 4),
                          child: Text(() {
                            final (a, n) = ((g['at'] as int) + 1, g['len'] as int);
                            final where = n == 1 ? 'Photo $a missing' : 'Photos $a to ${a + n - 1} missing';
                            return '$where, ${g['filled'] == true ? 'filled' : 'skipped'}';
                          }(), style: const TextStyle(fontSize: 13)),
                        ),
                      ),
                    ),
                    SmallButton('Compare', () => GapExplorer.show(context, s, g), icon: Icons.compare),
                  ],
                ),
                Choice<String?>(
                  {
                    null: 'Auto',
                    for (final e in gapNames.entries)
                      if (e.key != 'ai' || m.ai) e.key: e.value,
                    'hold': 'Hold',
                    'close': 'Skip',
                  },
                  g['how'] as String?,
                  (v) => s.edit({
                    'gaps': {'${g['at']}': v},
                  }),
                ),
              ],
            ),
          ),
      ],
    );
  }
}

/// Smoothing ranges after giving photos `from` to `to` `per` AI pictures between each two
/// (0 for none). Parts of earlier ranges outside them are kept. One photo means between it
/// and the next.
List<Map<String, dynamic>> smoothRanges(List<Map<String, dynamic>> old, int from, int to, int per) {
  if (to <= from) to = from + 1;
  final out = <Map<String, dynamic>>[];
  for (final r in old) {
    final (a, b) = (r['from'] as int, r['to'] as int);
    if (b <= from || a >= to) {
      out.add(r);
      continue;
    }
    if (a < from) out.add({...r, 'to': from});
    if (b > to) out.add({...r, 'from': to});
  }
  if (per > 0) out.add({'from': from, 'to': to, 'per': per});
  out.sort((x, y) => (x['from'] as int).compareTo(y['from'] as int));
  return out;
}
