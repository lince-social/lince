def park_release:
  length == 1 and (.[0] |
    type == "object" and
    all(.version, .revision, .target; type == "string" and length > 0) and
    (.target | endswith("-linux-gnu")) and
    .optimized == true and
    (.features | del(.facade)) == {ui: true, instinct: true, park: true});

def institute_release:
  park_release and (.[0] |
    .instrumented == false and .profile == "release" and .opt_level == "3" and .features.facade == true);

def desktop_build($revision; $target; $mode):
  length == 1 and .[0].revision == $revision and .[0].target == $target and
  (if $mode == "release" then institute_release
   elif $mode == "debug" then
     (.[0] | .instrumented == false and .profile == "debug" and .optimized == false and
      (.opt_level == "0" or .opt_level == "1") and
      .features == {ui: true, instinct: true, park: true, facade: true})
   else false end);
