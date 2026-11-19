import CoreAudio
import Foundation

// 抓取整机系统混音（macOS 14.2+ Core Audio Process Tap），混成单声道 float32 写到标准输出：
// 先写 4 字节小端采样率，之后是连续样本。只供定位条计算律动，不保存、不上传；标准输入关闭（父进程停止或退出）时结束。
// 首次开始抓取时系统弹出「系统音频录制」授权（文案在 Info.plist 的 NSAudioCaptureUsageDescription）；拒绝后只能收到静音。
// 退出码：2 表示当前系统不支持，父进程不再重启；1 表示设备或权限之外的运行错误。

struct TapError: Error {
  let message: String
}

func fail(_ message: String, code: Int32) -> Never {
  FileHandle.standardError.write(Data("\(message)\n".utf8))
  exit(code)
}

func check(_ status: OSStatus, _ message: String) throws {
  if status != noErr { throw TapError(message: "\(message)（\(status)）") }
}

func address(_ selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
  AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
}

func defaultOutputUID() throws -> String {
  var selector = address(kAudioHardwarePropertyDefaultSystemOutputDevice)
  var device = AudioObjectID(kAudioObjectUnknown)
  var size = UInt32(MemoryLayout<AudioObjectID>.size)
  try check(AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &selector, 0, nil, &size, &device), "读取默认输出设备失败")
  var uidAddress = address(kAudioDevicePropertyDeviceUID)
  var uid: Unmanaged<CFString>?
  size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
  try check(AudioObjectGetPropertyData(device, &uidAddress, 0, nil, &size, &uid), "读取输出设备标识失败")
  guard let value = uid?.takeRetainedValue() else { throw TapError(message: "输出设备没有标识") }
  return value as String
}

func writeSamples(_ samples: [Float]) {
  let written = samples.withUnsafeBytes { fwrite($0.baseAddress, 1, $0.count, stdout) }
  // 管道已关闭：父进程不再读取，直接结束。
  if written != samples.count * MemoryLayout<Float>.size || fflush(stdout) != 0 { exit(0) }
}

// 聚合设备的输入里，主设备自带的输入声道（如声卡、带麦克风的耳机）排在前面，抓取的系统混音排在最后；
// 只从末尾取出属于混音的缓冲区（共 tapChannels 个声道），各声道相加取平均。Process Tap 输出 32 位浮点。
func mono(_ buffers: UnsafeMutableAudioBufferListPointer, tapChannels: Int) -> [Float] {
  var tapBuffers: [AudioBuffer] = []
  var channels = 0
  for buffer in buffers.reversed() where buffer.mNumberChannels > 0 && channels < tapChannels {
    tapBuffers.append(buffer)
    channels += Int(buffer.mNumberChannels)
  }
  let frames = tapBuffers.map { Int($0.mDataByteSize) / (MemoryLayout<Float>.size * Int($0.mNumberChannels)) }.max() ?? 0
  guard frames > 0, channels > 0 else { return [] }
  var result = [Float](repeating: 0, count: frames)
  for buffer in tapBuffers {
    guard let data = buffer.mData?.assumingMemoryBound(to: Float.self), buffer.mNumberChannels > 0 else { continue }
    let width = Int(buffer.mNumberChannels)
    let count = min(frames, Int(buffer.mDataByteSize) / (MemoryLayout<Float>.size * width))
    for frame in 0..<count {
      for channel in 0..<width { result[frame] += data[frame * width + channel] }
    }
  }
  let scale = 1 / Float(channels)
  return result.map { $0 * scale }
}

@available(macOS 14.2, *)
func start() throws {
  let description = CATapDescription(stereoGlobalTapButExcludeProcesses: [])
  description.isPrivate = true
  description.muteBehavior = .unmuted
  var tap = AudioObjectID(kAudioObjectUnknown)
  try check(AudioHardwareCreateProcessTap(description, &tap), "创建系统音频抓取失败")

  var formatAddress = address(kAudioTapPropertyFormat)
  var format = AudioStreamBasicDescription()
  var size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
  try check(AudioObjectGetPropertyData(tap, &formatAddress, 0, nil, &size, &format), "读取系统音频格式失败")
  guard format.mFormatID == kAudioFormatLinearPCM, format.mFormatFlags & kAudioFormatFlagIsFloat != 0, format.mBitsPerChannel == 32 else {
    throw TapError(message: "不支持的系统音频格式")
  }

  // ACT: 聚合设备以启动时的默认输出为主设备；切换输出设备后由父进程按退出重启，不在这里监听设备变化。
  let outputUID = try defaultOutputUID()
  let aggregate: [String: Any] = [
    kAudioAggregateDeviceNameKey: "Coda Music Pulse",
    kAudioAggregateDeviceUIDKey: UUID().uuidString,
    kAudioAggregateDeviceMainSubDeviceKey: outputUID,
    kAudioAggregateDeviceIsPrivateKey: true,
    kAudioAggregateDeviceIsStackedKey: false,
    kAudioAggregateDeviceTapAutoStartKey: true,
    kAudioAggregateDeviceSubDeviceListKey: [[kAudioSubDeviceUIDKey: outputUID]],
    kAudioAggregateDeviceTapListKey: [[kAudioSubTapDriftCompensationKey: true, kAudioSubTapUIDKey: description.uuid.uuidString]],
  ]
  var device = AudioObjectID(kAudioObjectUnknown)
  try check(AudioHardwareCreateAggregateDevice(aggregate as CFDictionary, &device), "创建聚合音频设备失败")

  var rate = UInt32(format.mSampleRate.rounded()).littleEndian
  guard fwrite(&rate, 1, 4, stdout) == 4, fflush(stdout) == 0 else { exit(0) }

  var procID: AudioDeviceIOProcID?
  let queue = DispatchQueue(label: "codaMusicPulse")
  let tapChannels = Int(max(format.mChannelsPerFrame, 1))
  try check(AudioDeviceCreateIOProcIDWithBlock(&procID, device, queue) { _, input, _, _, _ in
    writeSamples(mono(UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: input)), tapChannels: tapChannels))
  }, "注册音频回调失败")
  try check(AudioDeviceStart(device, procID), "开始抓取系统音频失败")
}

@main
struct SystemAudioTap {
  static func main() {
    signal(SIGPIPE, SIG_IGN)
    guard #available(macOS 14.2, *) else { fail("系统音频律动需要 macOS 14.2 或更高版本", code: 2) }
    // 私有聚合设备与抓取对象随进程退出由系统回收。
    Thread {
      _ = FileHandle.standardInput.readDataToEndOfFile()
      exit(0)
    }.start()
    do { try start() } catch let error as TapError { fail(error.message, code: 1) } catch { fail("\(error)", code: 1) }
    dispatchMain()
  }
}
