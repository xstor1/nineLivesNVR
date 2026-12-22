# Exports detection models. Python is used only here, never by nvr itself.
FROM python:3.13-slim-trixie
RUN pip install --no-cache-dir --index-url https://download.pytorch.org/whl/cpu torch==2.16.0 \
 && pip install --no-cache-dir transformers==5.27.1 onnx==1.24.0 onnxruntime==1.32.0 numpy
COPY export.py /export.py
ENV HF_HUB_OFFLINE=1 HOME=/tmp
ENTRYPOINT ["python", "/export.py"]
