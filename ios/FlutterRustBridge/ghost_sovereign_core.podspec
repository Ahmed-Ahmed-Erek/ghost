Pod::Spec.new do |spec|
  spec.name = 'ghost_sovereign_core'
  spec.version = '7.7.0'
  spec.summary = 'Rust core for Ghost Sovereign'
  spec.homepage = 'https://github.com/16795idjn/ghost'
  spec.license = { :type => 'Proprietary' }
  spec.author = { 'Ghost Sovereign' => 'maintainers@ghost-sovereign.com' }
  spec.source = { :git => 'https://github.com/16795idjn/ghost.git', :tag => spec.version.to_s }
  spec.platform = :ios, '13.0'
  spec.vendored_frameworks = 'Frameworks/ghost_sovereign_core.xcframework'
  spec.preserve_paths = 'Frameworks/ghost_sovereign_core.xcframework'
end
