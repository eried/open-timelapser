# Third-party software shipped with Open Timelapser

## rife-ncnn-vulkan and the RIFE v4.6 model (all apps)

Makes the AI in-between pictures. Copied into `rife/` next to the app by
`tool/get_rife.ps1` or `tool/get_rife.sh` from the official release
<https://github.com/nihui/rife-ncnn-vulkan/releases/tag/20221029>.

- rife-ncnn-vulkan: MIT License, Copyright (c) 2020 nihui. The full text ships as `rife/LICENSE`.
- RIFE (Real-Time Intermediate Flow Estimation) model: MIT License, Copyright (c) 2021 hzwer
  (<https://github.com/hzwer/ECCV2022-RIFE>).
- `vcomp140.dll`: the Microsoft Visual C++ OpenMP runtime, as shipped in that release.
- Android: `librife.so` is the same program, built from the official source of that release by
  `tool/get_rife_android.sh`. It contains ncnn (BSD 3-Clause, Copyright (c) 2017 THL A29 Limited,
  a Tencent company), libwebp (BSD 3-Clause, Copyright (c) 2010 Google Inc.) and glslang (BSD
  3-Clause and others, Copyright (c) The Khronos Group Inc. and others).

## Barlow Condensed (all apps)

The clock's own font: SIL Open Font License 1.1, Copyright 2017 The Barlow Project Authors
(<https://github.com/jpt/barlow>). The licence is in `engine/core/assets/barlow_license.txt`.

## FFmpeg (Linux app)

Not shipped. The app runs the `ffmpeg` and `ffprobe` programs of the system it is on, under the
licence they were installed with.
