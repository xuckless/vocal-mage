{
  "variables": {
    "lib_dir%": "<!(node -p \"process.env.VOCAL_MAGE_LIB_DIR\")"
  },
  "targets": [
    {
      "target_name": "addon",
      "sources": ["src/addon.c"],
      "include_dirs": ["../../crates/vocal-mage-ffi/include"],
      "conditions": [
        ["OS=='win'", {
          "libraries": ["<(lib_dir)/vocal_mage.dll.lib"]
        }, {
          "libraries": ["-L<(lib_dir)", "-lvocal_mage"]
        }],
        ["OS=='linux'", {
          "ldflags": ["-Wl,-rpath,'$$ORIGIN'"]
        }],
        ["OS=='mac'", {
          "xcode_settings": { "OTHER_LDFLAGS": ["-Wl,-rpath,@loader_path"] }
        }]
      ]
    }
  ]
}
