/// Folders, files, cards and finished videos, the way each system does them.
library;

import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';

/// Phones have no windows, keys or mouse, and their own storage rules.
/// Tests change it.
bool onPhone = Platform.isAndroid || Platform.isIOS;

const _files = MethodChannel('opentimelapser/files');

/// Where the app keeps its things on a phone, and where photos and videos go. Set by [findPlaces].
String phoneRoot = '', phoneMovies = '', phonePictures = '';

/// A drive that holds a camera's photos.
class Drive {
  const Drive(this.name, this.path);
  final String name, path;
}

Future<void> findPlaces() async {
  if (!Platform.isAndroid) return;
  phoneRoot = (await _files.invokeMethod<String>('root'))!;
  phoneMovies = (await _files.invokeMethod<String>('movies'))!;
  phonePictures = (await _files.invokeMethod<String>('pictures'))!;
}

/// Calls [f] when a card came or went, or the app came back into sight.
void onDrives(void Function()? f) {
  if (!Platform.isAndroid) return;
  _files.setMethodCallHandler(f == null ? null : (_) async => f());
}

/// Whether the app may read photos where they are. Only phones ask.
Future<bool> mayRead() async => !Platform.isAndroid || (await _files.invokeMethod<bool>('access') ?? false);

/// Opens the phone's own switch for it.
Future<void> askToRead() => _files.invokeMethod('ask_access');

/// Drives in these folders with a camera's photos on them, each once.
List<Drive> camerasIn(List<String> places) {
  final found = <Drive>[];
  for (final place in places) {
    try {
      for (final d in Directory(place).listSync().whereType<Directory>()) {
        if (Directory('${d.path}/DCIM').existsSync()) found.add(Drive('Camera on ${d.path.split('/').last}', '${d.path}/DCIM'));
      }
    } on FileSystemException {
      // No such place here, or it went away.
    }
  }
  return found;
}

/// Opens a finished video, or the folder it is in.
Future<void> openVideo(String path) => switch (Platform.operatingSystem) {
  'windows' => Process.run('explorer.exe', [path]),
  'macos' => Process.run('open', [path]),
  _ => Process.run('xdg-open', [path]),
};
Future<void> showVideo(String path) => switch (Platform.operatingSystem) {
  'windows' => Process.run('explorer.exe', ['/select,$path']),
  'macos' => Process.run('open', ['-R', path]),
  _ => Process.run('xdg-open', [File(path).parent.path]),
};

/// The folder this system keeps videos in, wherever it was moved and whatever it is called. Null
/// when the system does not say, or it is not there.
String? videosFolder(Map<String, String> env, [String? system]) {
  final at = switch (system ?? Platform.operatingSystem) {
    'windows' => _windowsVideos(),
    'linux' => _linuxVideos(env),
    _ => null,
  };
  return at != null && Directory(at).existsSync() ? at : null;
}

/// Linux names it in the user's language: `XDG_VIDEOS_DIR="$HOME/Vídeos"`.
String? _linuxVideos(Map<String, String> env) {
  final home = env['HOME'];
  if (home == null) return null;
  final config = env['XDG_CONFIG_HOME'] ?? '';
  try {
    final text = File('${config.isEmpty ? '$home/.config' : config}/user-dirs.dirs').readAsStringSync();
    final at = RegExp(r'^\s*XDG_VIDEOS_DIR="(.*)"', multiLine: true).firstMatch(text)?[1]?.replaceFirst(r'$HOME', home);
    // The home folder itself stands for none.
    return at == null || at.replaceFirst(RegExp(r'/+$'), '') == home ? null : at;
  } on FileSystemException {
    return null;
  }
}

String? _windowsVideos() {
  final shell = DynamicLibrary.open('shell32.dll').lookupFunction<Int32 Function(Pointer<Uint8>, Uint32, IntPtr, Pointer<Pointer<Utf16>>), int Function(Pointer<Uint8>, int, int, Pointer<Pointer<Utf16>>)>('SHGetKnownFolderPath');
  final free = DynamicLibrary.open('ole32.dll').lookupFunction<Void Function(Pointer<Utf16>), void Function(Pointer<Utf16>)>('CoTaskMemFree');
  final id = calloc<Uint8>(16), out = calloc<Pointer<Utf16>>();
  try {
    // FOLDERID_Videos, 18989B1D-99B5-455B-841C-AB7C74E4DDFC, as it lies in memory.
    id.asTypedList(16).setAll(0, const [0x1D, 0x9B, 0x98, 0x18, 0xB5, 0x99, 0x5B, 0x45, 0x84, 0x1C, 0xAB, 0x7C, 0x74, 0xE4, 0xDD, 0xFC]);
    final path = shell(id, 0, 0, out) == 0 ? out.value.toDartString() : null;
    free(out.value);
    return path;
  } finally {
    calloc
      ..free(id)
      ..free(out);
  }
}

/// Opens a folder in the system's file manager.
Future<void> openFolder(String path) => openVideo(Platform.isWindows ? path.replaceAll('/', r'\') : path);

/// Opens a page in the browser.
Future<void> openPage(String address) => switch (Platform.operatingSystem) {
  'android' => _files.invokeMethod('web', address),
  'windows' => Process.run('rundll32.exe', ['url.dll,FileProtocolHandler', address]),
  'macos' => Process.run('open', [address]),
  _ => Process.run('xdg-open', [address]),
};

/// Drives with photos from a camera on them.
Future<List<Drive>> drives() async {
  if (Platform.isWindows) {
    return [
      for (final c in 'DEFGHIJKLMNOPQRSTUVWXYZ'.split(''))
        if (Directory('$c:/DCIM').existsSync()) Drive('Camera on $c:', '$c:/DCIM'),
    ];
  }
  if (Platform.isMacOS) return camerasIn(['/Volumes']);
  if (Platform.isLinux) {
    final user = Platform.environment['USER'] ?? '';
    return camerasIn(['/run/media/$user', '/media/$user', '/media']);
  }
  if (!Platform.isAndroid) return const [];
  return [
    for (final d in await _files.invokeListMethod<Map<Object?, Object?>>('cards') ?? const <Map<Object?, Object?>>[])
      if (d case {'name': final String name, 'path': final String path})
        // A drive without the folder cameras use may still hold photos.
        Drive(name, Directory('$path/DCIM').existsSync() ? '$path/DCIM' : path),
  ];
}

Future<String?> pickFolder({String button = 'Open', String? from}) =>
    Platform.isAndroid ? _files.invokeMethod<String>('folder') : getDirectoryPath(confirmButtonText: button, initialDirectory: from);

/// Asks for one file. Phones know kinds of files, such as `video/*`, rather than endings.
Future<String?> pickFile(String label, List<String> endings, List<String> kinds, {String? button}) async => Platform.isAndroid
    ? _files.invokeMethod<String>('file', kinds)
    : (await openFile(
        acceptedTypeGroups: [XTypeGroup(label: label, extensions: endings)],
        confirmButtonText: button,
      ))?.path;

/// Tells the gallery about a new video, and gives its address there.
Future<String?> madeVideo(String path) => _files.invokeMethod<String>('made', path);
Future<void> playVideo(String address) => _files.invokeMethod('play', address);
Future<void> shareVideo(String address) => _files.invokeMethod('share', address);

String? _said;

/// Keeps the phone working with the screen off. Null when there is nothing to do.
/// Its progress is shown in the notifications, which a phone may first [ask] about.
void working(String? what, {double? part, bool ask = false}) {
  if (!Platform.isAndroid) return;
  final now = what == null ? null : '$what ${((part ?? -1) * 100).round()}';
  if (now == _said) return;
  _said = now;
  what == null ? _files.invokeMethod<void>('idle') : _files.invokeMethod<void>('busy', {'text': what, 'part': part, 'ask': ask});
}
