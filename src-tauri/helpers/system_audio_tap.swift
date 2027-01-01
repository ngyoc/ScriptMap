// ScriptMap macOS 14.2+ ネイティブシステム音声キャプチャヘルパー（CoreAudio Process Tap）
// 仮想ドライバ不要で PC 上の相手音声（Zoom / Meet / Teams 等）を自プロセス除外で 16kHz Float32 PCM として stdout へ配信する。
// プロトコル:
//   起動成功時: stderr に "READY\n" を出力
//   エラー時:   stderr に "ERROR:<理由>\n" を出力して非0終了
//   音声出力:   stdout に 16kHz モノラル Little-Endian Float32 PCM を連続出力

import Foundation
import CoreAudio
import AudioToolbox

func emitStderr(_ line: String) {
    if let data = (line + "\n").data(using: .utf8) {
        FileHandle.standardError.write(data)
    }
}

// SIGPIPE で異常終了しないよう無視（親プロセス終了時のパイプ切断を安全に検知して後始末）
signal(SIGPIPE, SIG_IGN)

var shouldStop = false
let stopSourceInt = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
let stopSourceTerm = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)

// コマンドライン引数から除外する親 PID を取得
var excludePids: [pid_t] = [getpid()]
let args = CommandLine.arguments
var idx = 1
while idx < args.count {
    if args[idx] == "--exclude-pid", idx + 1 < args.count, let pid = Int32(args[idx + 1]) {
        excludePids.append(pid)
        idx += 2
    } else {
        idx += 1
    }
}

guard #available(macOS 14.2, *) else {
    emitStderr("ERROR:macOS 14.2 以降が必要です")
    exit(2)
}

func translatePidToAudioObjectID(_ pid: pid_t) -> AudioObjectID? {
    var address = AudioObjectPropertyAddress(
        mSelector: kAudioHardwarePropertyTranslatePIDToProcessObject,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var pidValue = pid
    var processObjectID: AudioObjectID = kAudioObjectUnknown
    var dataSize = UInt32(MemoryLayout<AudioObjectID>.size)
    let status = AudioObjectGetPropertyData(
        AudioObjectID(kAudioObjectSystemObject),
        &address,
        UInt32(MemoryLayout<pid_t>.size),
        &pidValue,
        &dataSize,
        &processObjectID
    )
    if status == noErr && processObjectID != kAudioObjectUnknown {
        return processObjectID
    }
    return nil
}

let excludeObjects: [AudioObjectID] = excludePids.compactMap { translatePidToAudioObjectID($0) }

let tapDesc = CATapDescription(stereoGlobalTapButExcludeProcesses: excludeObjects)
tapDesc.name = "ScriptMap System Audio Tap"
tapDesc.isPrivate = true
tapDesc.muteBehavior = .unmuted

var tapID: AudioObjectID = kAudioObjectUnknown
let createTapStatus = AudioHardwareCreateProcessTap(tapDesc, &tapID)
if createTapStatus != noErr || tapID == kAudioObjectUnknown {
    emitStderr("ERROR:PERMISSION_OR_TAP_FAILED(\(createTapStatus))")
    exit(3)
}

var aggregateDeviceID: AudioObjectID = kAudioObjectUnknown
var ioProcID: AudioDeviceIOProcID?

func cleanup() {
    if let proc = ioProcID, aggregateDeviceID != kAudioObjectUnknown {
        AudioDeviceStop(aggregateDeviceID, proc)
        AudioDeviceDestroyIOProcID(aggregateDeviceID, proc)
        ioProcID = nil
    }
    if aggregateDeviceID != kAudioObjectUnknown {
        AudioHardwareDestroyAggregateDevice(aggregateDeviceID)
        aggregateDeviceID = kAudioObjectUnknown
    }
    if tapID != kAudioObjectUnknown {
        AudioHardwareDestroyProcessTap(tapID)
        tapID = kAudioObjectUnknown
    }
}

// 仮想 Aggregate Device に Process Tap を接続
let aggUid = "io.github.ngyoc.scriptmap.tap.\(UUID().uuidString)"
let tapList: [[String: Any]] = [
    [
        kAudioSubTapUIDKey as String: tapDesc.uuid.uuidString,
        kAudioSubTapDriftCompensationKey as String: true
    ]
]
let aggDesc: [String: Any] = [
    kAudioAggregateDeviceNameKey as String: "ScriptMap Tap Aggregate",
    kAudioAggregateDeviceUIDKey as String: aggUid,
    kAudioAggregateDeviceIsPrivateKey as String: true,
    kAudioAggregateDeviceIsStackedKey as String: false,
    kAudioAggregateDeviceTapAutoStartKey as String: true,
    kAudioAggregateDeviceTapListKey as String: tapList
]

let createAggStatus = AudioHardwareCreateAggregateDevice(aggDesc as CFDictionary, &aggregateDeviceID)
if createAggStatus != noErr || aggregateDeviceID == kAudioObjectUnknown {
    cleanup()
    emitStderr("ERROR:AGGREGATE_CREATE_FAILED(\(createAggStatus))")
    exit(4)
}

// 実際のストリームフォーマット（サンプルレート・チャンネル数）を取得
var asbd = AudioStreamBasicDescription()
var asbdSize = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
var fmtAddr = AudioObjectPropertyAddress(
    mSelector: kAudioDevicePropertyStreamFormat,
    mScope: kAudioDevicePropertyScopeInput,
    mElement: kAudioObjectPropertyElementMain
)
let fmtStatus = AudioObjectGetPropertyData(aggregateDeviceID, &fmtAddr, 0, nil, &asbdSize, &asbd)
let inputSampleRate: Double = (fmtStatus == noErr && asbd.mSampleRate >= 8000.0) ? asbd.mSampleRate : 48000.0
let targetRate: Double = 16000.0
let step: Double = inputSampleRate / targetRate
var resamplePhase: Double = 0.0
var lastMonoSample: Float = 0.0
let stdoutFd = STDOUT_FILENO

let ioStatus = AudioDeviceCreateIOProcIDWithBlock(&ioProcID, aggregateDeviceID, nil) { _, inInputData, _, _, _ in
    if shouldStop { return }
    let abl = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: inInputData))
    if abl.isEmpty { return }

    // 入力バッファからモノラル Float32 配列を生成
    var mono: [Float] = []
    if abl.count == 1 {
        let buf = abl[0]
        guard let mData = buf.mData, buf.mDataByteSize > 0 else { return }
        let ch = max(1, Int(buf.mNumberChannels))
        let totalFloats = Int(buf.mDataByteSize) / MemoryLayout<Float>.size
        let frames = totalFloats / ch
        if frames <= 0 { return }
        let ptr = mData.assumingMemoryBound(to: Float.self)
        mono.reserveCapacity(frames)
        if ch == 1 {
            for f in 0..<frames { mono.append(ptr[f]) }
        } else {
            let inv = 1.0 / Float(ch)
            for f in 0..<frames {
                var sum: Float = 0
                let base = f * ch
                for c in 0..<ch { sum += ptr[base + c] }
                mono.append(sum * inv)
            }
        }
    } else {
        // Non-interleaved バッファ（複数チャンネル）
        guard abl[0].mData != nil, abl[0].mDataByteSize > 0 else { return }
        let frames = Int(abl[0].mDataByteSize) / MemoryLayout<Float>.size
        if frames <= 0 { return }
        mono = [Float](repeating: 0, count: frames)
        var validCh = 0
        for buf in abl {
            guard let mData = buf.mData else { continue }
            let bufFrames = Int(buf.mDataByteSize) / MemoryLayout<Float>.size
            if bufFrames < frames { continue }
            let ptr = mData.assumingMemoryBound(to: Float.self)
            for f in 0..<frames { mono[f] += ptr[f] }
            validCh += 1
        }
        if validCh > 1 {
            let inv = 1.0 / Float(validCh)
            for f in 0..<frames { mono[f] *= inv }
        }
    }

    if mono.isEmpty { return }

    // 16kHz リサンプリング
    var outSamples: [Float] = []
    outSamples.reserveCapacity(Int(Double(mono.count) / step) + 4)
    let lenD = Double(mono.count)
    while resamplePhase < lenD {
        let i0 = Int(floor(resamplePhase))
        let frac = Float(resamplePhase - Double(i0))
        let s0 = i0 < 0 ? lastMonoSample : mono[min(i0, mono.count - 1)]
        let s1 = (i0 + 1 < mono.count) ? mono[i0 + 1] : s0
        outSamples.append(s0 + (s1 - s0) * frac)
        resamplePhase += step
    }
    resamplePhase -= lenD
    if let last = mono.last { lastMonoSample = last }

    if outSamples.isEmpty { return }
    let written = outSamples.withUnsafeBytes { rawBuf -> Int in
        guard let base = rawBuf.baseAddress else { return 0 }
        return Darwin.write(stdoutFd, base, rawBuf.count)
    }
    if written < 0 {
        shouldStop = true
        DispatchQueue.main.async {
            cleanup()
            exit(0)
        }
    }
}

if ioStatus != noErr || ioProcID == nil {
    cleanup()
    emitStderr("ERROR:IOPROC_FAILED(\(ioStatus))")
    exit(5)
}

let startStatus = AudioDeviceStart(aggregateDeviceID, ioProcID)
if startStatus != noErr {
    cleanup()
    emitStderr("ERROR:DEVICE_START_FAILED(\(startStatus))")
    exit(6)
}

stopSourceInt.setEventHandler {
    shouldStop = true
    cleanup()
    exit(0)
}
stopSourceTerm.setEventHandler {
    shouldStop = true
    cleanup()
    exit(0)
}
signal(SIGINT, SIG_IGN)
signal(SIGTERM, SIG_IGN)
stopSourceInt.resume()
stopSourceTerm.resume()

emitStderr("READY")
RunLoop.main.run()
