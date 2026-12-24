#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat > "$tmp/main.swift" <<'SWIFT'
import AppKit
import MetalKit
let device = MTLCreateSystemDefaultDevice()!
let source = NSImage(contentsOfFile:"Examples/CellUseDemo/SkydiveHero.png")!.cgImage(forProposedRect:nil,context:nil,hints:nil)!
let glass = try SkydiveGlass(device:device,image:source,samples:1)
let size = 360
let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat:.bgra8Unorm,width:size,height:size,mipmapped:false)
descriptor.usage = .renderTarget
descriptor.storageMode = .shared
let target = device.makeTexture(descriptor:descriptor)!
descriptor.pixelFormat = .depth32Float
descriptor.storageMode = .private
let depth = device.makeTexture(descriptor:descriptor)!
for i in [0,3,7] {
    let pass = MTLRenderPassDescriptor()
    let color = pass.colorAttachments[0]!
    color.texture = target
    color.clearColor = MTLClearColorMake(0.93,0.96,1,1)
    color.loadAction = .clear
    color.storeAction = .store
    pass.depthAttachment.texture = depth
    pass.depthAttachment.loadAction = .clear
    pass.depthAttachment.clearDepth = 1
    let buffer = glass.queue.makeCommandBuffer()!
    glass.draw(buffer.makeRenderCommandEncoder(descriptor:pass)!,time:Float(i),listening:0)
    buffer.commit()
    buffer.waitUntilCompleted()
    precondition(buffer.status == .completed)
    var data = [UInt8](repeating:0,count:size*size*4)
    target.getBytes(&data,bytesPerRow:size*4,from:MTLRegionMake2D(0,0,size,size),mipmapLevel:0)
    let image = data.withUnsafeMutableBytes { bytes in
        CGContext(data:bytes.baseAddress,width:size,height:size,bitsPerComponent:8,bytesPerRow:size*4,space:CGColorSpaceCreateDeviceRGB(),bitmapInfo:CGImageAlphaInfo.premultipliedFirst.rawValue|CGBitmapInfo.byteOrder32Little.rawValue)!.makeImage()!
    }
    if CommandLine.arguments.count>1 {
        try NSBitmapImageRep(cgImage:image).representation(using:.png,properties:[:])!.write(to:URL(fileURLWithPath:CommandLine.arguments[1]+"/pose-\(i).png"))
    }
    precondition(data[(size*size/2+size/2)*4+2] < 120)
}
print("Rendered three Skydive poses on Metal")
SWIFT
swiftc -swift-version 6 Examples/CellUseDemo/SkydiveGlass.swift "$tmp/main.swift" -o "$tmp/check"
"$tmp/check" "$@"
