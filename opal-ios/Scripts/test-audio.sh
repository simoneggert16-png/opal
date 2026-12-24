#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat > "$tmp/main.swift" <<'SWIFT'
import Foundation
func sample(_ packets:Int, _ seconds:Double, energy:Double = 0) -> MediaCounters {
    var c = MediaCounters()
    c.include(type:"outbound-rtp",values:["kind":"audio" as NSString,"packetsSent":NSNumber(value:packets)])
    c.include(type:"outbound-rtp",values:["kind":"video" as NSString,"packetsSent":100 as NSNumber])
    c.include(type:"media-source",values:["kind":"audio" as NSString,"totalSamplesDuration":NSNumber(value:seconds),"totalAudioEnergy":NSNumber(value:energy)])
    return c
}
var meter = VoiceMeter()
let zero = [0,0,0,0,0]
precondition(meter.sample(0) == zero)
precondition(meter.sample(0x100012348) == [2,4,8,3,1])
precondition(meter.sample(0x600012348) == [2,4,8,3,1])
precondition(meter.sample(0x600012348) == zero)
precondition(meter.sample(0xB00000000) == zero)
print("Voice meter center, sustained speech, stale input and silence passed")
var island = IslandEnvelope()
precondition(island.update(zero) == nil)
precondition(island.update([1,1,1,1,1]) == nil)
let peak = [0,0,8,0,0]
precondition(island.update(peak) == [2,4,8,4,2])
for _ in 0..<600 { precondition(island.update(peak) == nil) }
precondition(island.update(zero) == nil)
precondition(island.update(zero) == zero)
precondition(island.update(zero) == nil)
// Stale outer-only history must not re-trigger after silence.
precondition(island.update([2,0,0,0,0]) == nil)
// Fresh onset triggers immediately on newest 40 ms window.
precondition(island.update([0,0,2,0,0]) == [1,1,2,1,1])
// Soft-to-loud fast attack catches loud vowel within 2 ticks (80 ms).
precondition(island.update([0,2,8,0,0]) == nil)
let attacked = island.update([2,8,8,0,0])
precondition(attacked != nil && attacked![2] == 8)
// Crisp release clears in 2 quiet ticks (80 ms) even while 60-100 ms outer slots still hold old speech.
precondition(island.update([8,0,0,8,8]) == nil)
precondition(island.update([0,0,0,0,8]) == zero)
// Anti-flooding check: adversarial alternating input stays bounded (>= 2 ticks = 80 ms between updates).
var flood = IslandEnvelope()
var published = [Int]()
for tick in 0..<250 {
    let active = (tick % 3) == 0
    let frame = active ? [0,8,8,0,0] : zero
    if flood.update(frame) != nil { published.append(tick) }
}
precondition(!published.isEmpty && published.count <= 125)
for i in 1..<published.count { precondition(published[i] - published[i-1] >= 2) }
print("Island envelope fast attack, crisp release, noise gate and anti-flooding passed")
let initial = sample(0,0)
precondition(initial.audioPackets == 0 && initial.videoPackets == 100 && initial.energy == 0)
var health = AudioHealth(now:0)
precondition(health.update(initial,now:0.4) == .pending)
precondition(health.update(sample(45,0.9),now:1) == .pending)
precondition(health.update(sample(100,2),now:2) == .restart)
precondition(health.update(sample(145,2.899),now:3) == .pending)
precondition(health.update(sample(200,4),now:4) == .quiet)
precondition(health.update(sample(250,5,energy:0.01),now:5) == .flowing)
precondition(health.update(sample(300,6,energy:0.01),now:6) == .flowing)
precondition(health.update(sample(350,6,energy:0.01),now:9) == .stalled)
var stalled = AudioHealth(now:0)
precondition(stalled.update(initial,now:0.1) == .pending)
precondition(stalled.update(sample(100,0),now:3) == .restart)
precondition(stalled.update(sample(120,1,energy:0.001),now:4) == .flowing)
var noVideo = AudioHealth(now:0)
precondition(noVideo.update(MediaCounters(reportsVideo:true),now:7) == .noVideo)
var muted = AudioHealth(now:0)
precondition(muted.update(initial,now:0.5) == .pending)
precondition(muted.update(sample(0,4),now:4) == .restart)
precondition(muted.update(sample(0,8),now:8) == .stalled)
var resumed = AudioHealth(now:50)
precondition(resumed.update(sample(10,5),now:50.1) == .pending)
precondition(resumed.update(sample(10,5),now:50.5) == .pending)
precondition(resumed.update(sample(15,5.5,energy:0.001),now:51) == .flowing)
var direct = AudioHealth(now:0)
var baseline = sample(0,0)
baseline.rawSignal = false
baseline.deliveredFrames = 0
precondition(direct.update(baseline,now:0.1) == .pending)
var audible = sample(45,0.9)
audible.rawSignal = true
audible.deliveredFrames = 43200
precondition(direct.update(audible,now:1) == .flowing)
var frozen = sample(200,4,energy:0.1)
frozen.rawSignal = true
frozen.deliveredFrames = 43200
precondition(direct.update(frozen,now:4) == .restart)
var silent = AudioHealth(now:0)
precondition(silent.update(baseline,now:0.1) == .pending)
frozen.rawSignal = false
precondition(silent.update(frozen,now:2) == .restart)
var limited = AudioHealth(now:0)
precondition(limited.update(MediaCounters(audioPackets:1),now:0.1) == .pending)
precondition(limited.update(MediaCounters(audioPackets:2),now:0.5) == .flowing)
print("Audio counters, quiet input, stalled source, no outbound packets, recovery, resume and missing optional stats passed")
SWIFT
swiftc -swift-version 6 Examples/CellUseDemo/AudioHealth.swift "$tmp/main.swift" -o "$tmp/test"
"$tmp/test"

cat > "$tmp/wave.c" <<'C'
#include "Waveform.h"
#include <assert.h>
#include <stdio.h>
int main(void) {
    Waveform w = {0};
    int16_t audio[4800] = {0};
    const int16_t amplitude[] = {60,110,-200,350,INT16_MIN};
    for (int i=0; i<4800; i++) audio[i] = amplitude[i/960];
    assert(waveformAppend(&w,audio,959)==0);
    assert(waveformAppend(&w,audio+959,1)==0x100000001ULL);
    assert(waveformAppend(&w,audio+960,3840)==0x500012348ULL);
    int16_t quiet[4800] = {0};
    assert(waveformAppend(&w,quiet,4800)==0xa00000000ULL);
    for (int i=0;i<4800;i++) audio[i]=0;
    audio[4750]=32767;
    assert((waveformAppend(&w,audio,4800)&15)>0);
    puts("20 ms PCM windows, split callbacks, clipping, quiet and short bursts passed");
}
C
cc -std=c11 -IExamples/CellUseDemo "$tmp/wave.c" -o "$tmp/wave"
"$tmp/wave"
